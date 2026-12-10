# Commit dialog: staging support and partial (hunk) staging

Issue: #101

## Goal

The Commit dialog gets upstream's "Staging support (EXPERIMENTAL)" mode
(`docs/spec/spec-dialogs.md` §2.1 item 15):

1. A "Staging support (EXPERIMENTAL)" check box, remembered in git config
   `tgit.commitstagingsupport`, switches the file list to index-aware mode. Each row's check box
   shows the real index: checked (fully staged), a square (partially staged) or empty (not
   staged). Checking a row stages the whole file; unchecking it unstages the whole file.
2. In this mode the "View Patch>>" link is replaced by "Partial Staging>>" and
   "Partial Unstaging>>". They open the patch pane on the selected file in one of two modes:
   index to working tree (stage) or HEAD to index (unstage). The user selects lines in the pane
   and runs "Stage selected lines", "Stage selected hunks", "Unstage selected lines" or
   "Unstage selected hunks". The patch is built from the diff's own bytes and applied with
   `git apply --cached` (with `-R` to unstage).
3. In this mode Commit commits the index as it is: no `git add`, `git rm` or `git reset` before
   or after the commit. Amend, sign-off, author, date, new branch and the hooks are unchanged.
4. A partially staged file's staged and unstaged changes are shown apart by the two pane modes,
   as upstream does.
5. With the mode off (the default) the dialog behaves exactly as today.

The hunk and line logic is pure code in `koopagit-core` with unit tests, plus a test on a
scratch repository that stages one of two hunks.

Out of scope:

- "Save as..." in the patch pane's context menu (upstream's patch window has it in every mode).
- Staging in any dialog other than Commit. Upstream has it only there.
- A full list reload after each stage or unstage. Upstream asks for F5, and so does KoopaGit
  (see Decision 6).

Upstream references are to TortoiseGit `master` at commit `6f26b379`, read on 2026-12-10:
`src/TortoiseProc/CommitDlg.cpp`, `CommitDlg.h`, `PatchViewDlg.cpp`, `StagingOperations.cpp`,
`DiffLinesForStaging.cpp`, `src/Git/GitStatusListCtrl.cpp`, `src/Git/Git.cpp` and
`src/Resources/TortoiseProcENG.rc`. The KoopaGit code sits in
`crates/koopagit-dialogs/src/commit.rs`, `patchpane.rs`, `filelist.rs`, `filelist_actions.rs`,
`crates/koopagit-core/src/commit.rs`, `textfile.rs`, `git_cli.rs`, and
`crates/koopagit-ui/ui/commit.slint`, `patchpane.slint`, `common.slint`.

## Upstream behaviour

This is what the build adds to `docs/spec/spec-dialogs.md` §2.1, as a new paragraph
"**Staging support**" after "Index preparation when staging support is off", with these
references:

- **Start** (`CommitDlg.cpp:449-461`). When git config `tgit.commitstagingsupport` is true, the
  check box starts checked and `PrepareStagingSupport` runs. When `tgit.commitshowpatch` is also
  true, the patch window opens in staging mode ("Partial Staging"), not as "View Patch".
- **Toggling the check box** (`:3099-3137`). It closes the patch window (which writes
  `tgit.commitshowpatch` false), writes `tgit.commitstagingsupport` true or false, switches the
  list's check boxes to three states or back, and reloads the list. Turning it on shows the
  message `IDS_TIPSTAGINGMODE` (RC:5221) with "Do not show again", stored as `HintStagingMode`.
  It hides "View Patch>>" and shows "Partial Staging>>" and "Partial Unstaging>>"; turning it off
  does the reverse. The check box is disabled while the list loads (`:1371`, `:1482`).
- **Staging state** (`Git.cpp:3535-3577`, `:1366-1396`). With head = `HEAD`, or `HEAD~1` while
  amending without "Show diff to last commit": a path in both `git diff-index --cached <head>`
  and `git diff-files` is partially staged; only in the first, totally staged; only in the
  second, totally unstaged. Conflicted paths are always unstaged. In a repository without a
  commit, every index entry is staged, and partially staged when it is also in `git diff-files`.
- **Check marks** (`GitStatusListCtrl.cpp:678-684`). In this mode a row is checked when it is
  totally or partially staged. `SelectFilesForCommit` and the other pre-check rules do not
  apply. A partially staged row shows the indeterminate image (a grey square).
- **Clicking a check box** (`:1276-1335`). The image rotates unchecked, checked, indeterminate,
  then back to unchecked, but a click on a checked box goes to unchecked. So a click on a
  partially staged row unchecks it. Checking runs `GitStageEntry`; unchecking runs
  `GitUnstageEntry`. The same applies to every selected row when the clicked row is selected,
  and to Space. The "Check:" links (`:3300-3320`) stage unchecked or indeterminate rows and
  unstage checked rows, through `SetEntryCheck` (`:3508-3528`).
- **`GitStageEntry`** (`:931-945`): `git add -- <path>`. On failure: "Error staging file".
- **`GitUnstageEntry`** (`:947-983`): added → `git rm -f --cached -- <path>`; deleted or modified
  → `git reset -- <path>`; renamed → `git rm -f --cached -- <path>` and
  `git reset -- <old path>`; anything else → nothing. On failure: "Error unstaging file:\n" and
  git's output.
- **After a stage or unstage** the row's state is set from what was done. The status and group
  columns do not change until F5 (RC:5221).
- **Links** (`CommitDlg.cpp:2877-2911`, `CommitDlg.h:79-107`). "Partial Staging>>" opens the patch
  window titled "View Patch - index to working tree" and reads "Hide Staging<<" while it is open.
  "Partial Unstaging>>" opens it titled "View Patch - HEAD to index" and reads
  "Hide Unstaging<<". Clicking the other link switches the window to the other mode. Opening
  writes `tgit.commitshowpatch` true; closing writes false (`:2913-2935`).
- **The patch** (`:2409-2488`). Only the first selected row, never an unversioned row. Staging:
  `git diff -- [<old path>] <path>`. Unstaging: `git diff <head> --cached -- [<old path>] <path>`.
  The stage and unstage commands are enabled only for a row that is not added, deleted,
  missing, conflicted or a submodule (`EnableStaging`, `PatchViewDlg.cpp:104-131`).
- **Commands** (`PatchViewDlg.cpp:406-490`, `:502-535`, RC:3443-3455). The window's menu bar has
  "&Staging" with "Stage selected &lines" and "Stage selected &hunks", and "&Unstaging" with
  "Unstage selected &lines" and "Unstage selected &hunks". The context menu has "Save as..." and
  the two commands of the current mode. The selection is the range of lines from the selection
  start to the selection end.
- **Hunks** (`StagingOperations.cpp:150-178`). The file header plus every hunk from the one that
  holds the selection's first line to the one that holds its last line, unchanged.
- **Lines** (`:180-338`). The same hunks; in the first and last of them, a change line outside the
  selection is changed: when staging, an unselected `-` line becomes a context line and an
  unselected `+` line is dropped; when unstaging, the reverse. The hunk header's counts are
  rewritten. A hunk with no selected change line is left out.
- **Applying** (`Git.cpp:812-840`). The patch is written to a temporary file and applied with
  `git apply --cached -- <file>` or `git apply --cached -R -- <file>`. An empty patch shows
  `IDS_ERROR_PARTIALSTAGING` "Invalid selection.\n\nIf this is a single-line file that has been
  modified, you must click the checkbox to stage or unstage the whole file." A git failure shows
  git's output. On success the row's state becomes totally staged or unstaged when the patch was
  the whole diff, else partially staged, and the patch is shown again
  (`CommitDlg.cpp:2550-2563`).
- **Commit** (`:754-773`, `:841`, `:968`). The index is used as it is. The commit runs even with
  nothing checked, and the re-add of unchecked added files after the commit is skipped.

The build also corrects §2.1 item 15 to say the links replace "View Patch>>", and adds the
`HintStagingMode` key to the list it already appears in (`spec-settings-remote.md`).

## Part 1: Core

### Byte-exact lines: `koopagit_core::textfile`

A new public function:

```rust
pub fn split_lines(bytes: &[u8]) -> Vec<Line>
```

It runs the existing private `split` on all of `bytes`, with no BOM handling and no read-only
fallback: a line ends after each LF, a CR right before the LF makes the terminator CRLF, and a
lone CR is part of the line. Each line's `text` is decoded for display only: as UTF-8 when the
line's bytes are valid UTF-8, else as Windows-1252. `bytes` plus `eol.bytes()` of every line,
joined, give back the input exactly. A unit test checks that for CRLF, lone CR, invalid UTF-8,
NUL bytes and a missing final newline.

### Raw patch bytes: `koopagit_core::git_cli::Capped`

`Capped` gets a `bytes: Vec<u8>` field: what git wrote, cut at the same place as `text`.
`text` stays the decoded form. `run_capped` fills both.

### The staging logic: `koopagit_core::staging` (new module)

#### Parsing a patch

```rust
pub enum LineKind { Command, Comment, Header, Position, Context, Added, Removed,
                    NoNewlineOld, NoNewlineNew, NoNewlineBoth, Other }
pub struct Hunk { pub start: usize, pub end: usize, pub old_start: u32, pub old_count: u32,
                  pub new_start: u32, pub new_count: u32 }
pub struct Patch { pub lines: Vec<Line>, pub kinds: Vec<LineKind>, pub hunks: Vec<Hunk> }
impl Patch { pub fn parse(bytes: &[u8]) -> Patch }
```

`parse` splits with `textfile::split_lines` and gives each line a kind, by upstream's states
(`CDiffLinesForStaging`), working on the line's bytes:

- Outside a file, a line starting with `diff ` is `Command` and starts a file. Anything else is
  `Other`.
- In a file before `--- `: `Comment` (the `index`, `new file mode`, `similarity` lines).
- `--- ` and then `+++ ` are `Header`.
- After `+++ `, a line `@@ -a[,b] +c[,d] @@...` is `Position` and starts a hunk. A missing count
  is 1. A header that does not parse ends the file (`Other`).
- In a hunk, while its counts are not used up: `+` is `Added`, `-` is `Removed`, a space is
  `Context`. A line starting with `\ ` is a "no newline" marker; its kind is `NoNewlineOld` after
  a `Removed` line, `NoNewlineNew` after an `Added` line and `NoNewlineBoth` after a `Context`
  line.
- When both counts are used up, a marker still belongs to the hunk. Any other line ends the hunk
  and is read again as right after `+++`: `@@ ` starts the next hunk, and anything else ends the
  file and is read again as outside a file, so `diff ` starts the next file.

`Hunk.start` is the `Position` line, `Hunk.end` the hunk's last line, a trailing marker included.
A hunk whose lines do not match its counts ends the parse there: the hunks found before it stay,
and it and the rest are `Other`.

#### Building the patch to apply

```rust
pub enum Direction { Stage, Unstage }
pub fn hunks_patch(p: &Patch, first: usize, last: usize) -> Option<Vec<u8>>
pub fn lines_patch(p: &Patch, first: usize, last: usize, dir: Direction) -> Option<Vec<u8>>
```

`first..=last` is the selected range of line indexes. A hunk is touched when any line from its
`start` to its `end` is in the range. Both functions write, for each file that has a written
hunk, the file's lines from its `Command` line to the line before its first `Position`, then its
written hunks. Every line is written as its own `bytes` and `eol`, never re-encoded. They return
`None` when no hunk is written.

- `hunks_patch` writes every touched hunk whole. The direction does not matter: unstaging applies
  the same text with `-R`.
- `lines_patch` writes every touched hunk with these changes. A change line is selected when its
  index is in the range.
  - `Stage`: a selected `+` or `-` line stays. An unselected `+` line is dropped. An unselected
    `-` line becomes a context line: its first byte `-` becomes a space.
  - `Unstage`: the same with `+` and `-` swapped. An unselected `-` line is dropped, and an
    unselected `+` line becomes a context line.
  - A context line always stays. A marker goes with the line above it: it stays when that line
    stays (as itself or as context) and is dropped when that line is dropped. Its position in
    the selection does not matter.
  - A hunk with no selected `+` or `-` line is not written.

Hunk headers of written hunks, in both functions, per file, in order, with `offset` starting
at 0:

- The new counts are the counts of the lines written: old = context + `-` lines, new = context +
  `+` lines.
- `old_before` is `old_start - 1` when the hunk's original old count is above 0, else
  `old_start`. `new_before` is `old_before + offset`.
- The written old start is `old_before + 1` when the new old count is above 0, else
  `old_before`. The written new start is `new_before + 1` when the new new count is above 0, else
  `new_before`.
- `offset` grows by the new new count minus the new old count.
- When the written starts and counts equal the original ones, the header line is written as it
  is. Otherwise it is written as `@@ -<old start>,<old count> +<new start>,<new count> @@`
  followed by the original bytes after the second `@@` (the function context and the line end).

So a hunk left out before a written one moves its new start, as git expects of a patch whose
hunks are applied in order.

#### Staging state

```rust
pub enum Staging { NotStaged, Partial, Staged }
pub fn staging_state(path: &str, conflicted: bool,
                     staged: &HashSet<String>, unstaged: &HashSet<String>) -> Staging
impl Repo {
    pub fn staged_paths(&self, base: &str, paths: &[String])
        -> Result<(HashSet<String>, HashSet<String>)>
}
```

`staging_state`: `NotStaged` when `conflicted`; `Partial` when the path is in both sets; `Staged`
when it is only in `staged`; `NotStaged` otherwise (only in `unstaged`, or in neither, as an
unversioned file is).

`staged_paths` runs `git diff-index --cached --name-only -z --no-renames <base> --` and
`git diff-files --name-only -z --no-renames --`, each followed by `paths` (no paths for the whole
tree; a long list runs in chunks with `chunk_args`). It returns the two sets of paths. `base` is
the empty tree in a repository without a commit, which gives upstream's "every index entry is
staged".

#### Whole-file commands

```rust
pub fn stage_commands(rows: &[CommitRow], stage: bool, base: &str, has_head: bool)
    -> Vec<Vec<String>>
```

The git command lines for checking (`stage`) or unchecking the rows, chunked with
`chunk_args`:

- Stage: one `git add -- <paths>` for every row's path (`GitStageEntry`).
- Unstage, by the row's `StatusEntry`:
  - Unversioned or ignored: nothing.
  - `staged` is `Added`, or there is no HEAD: `git rm -q -f --cached -- <path>`.
  - Renamed or copied: `git rm -q -f --cached -- <path>`, then `git reset -q <base> -- <old>`.
  - Anything else: `git reset -q <base> -- <path>`.
  - Order: all `rm` lines, then all `reset` lines.

`base` is the dialog's base (`commit::diff_base`): `HEAD~1` while amending without "Show diff to
last commit", else `HEAD`. Upstream always resets to `HEAD`; see Decision 7.

#### Diff and apply command lines

```rust
pub fn staging_diff_args(dir: Direction, base: &str) -> Vec<String>
pub fn apply_args(dir: Direction) -> Vec<String>
```

- `staging_diff_args(Stage, _)`: `-c diff.suppressBlankEmpty=false diff --no-color --no-ext-diff
  --no-textconv --no-relative -U3 --src-prefix=a/ --dst-prefix=b/`.
- `staging_diff_args(Unstage, base)`: the same plus `--cached <base>`.
- `apply_args(Stage)`: `apply --cached`; `apply_args(Unstage)`: `apply --cached -R`. The patch goes
  to git's standard input (`Git::output_bytes_with_input`), so no temporary file is written.

The options make git's output a patch that `git apply` takes back whatever the user's config
says: plain `a/` and `b/` prefixes (`diff.noprefix`, `diff.mnemonicPrefix`), no external diff and
no textconv filter, context lines that start with a space, three context lines (`diff.context`)
and paths from the repository root (`diff.relative`).

## Part 2: The Commit dialog

### The check box

- A `CheckBox` "Staging support (EXPERIMENTAL)". It sits at the left of a new row under the row
  of "Show Unversioned Files" ... "Message only". The links move to the right end of the new row
  (see Layout).
- On start, the dialog reads `git config --bool --get tgit.commitstagingsupport`. When it is
  true, the box starts checked and the mode is on from the first load.
- It is disabled while the list loads and while a staging command runs.
- Toggling it:
  1. closes the patch pane when it is open, which writes `tgit.commitshowpatch` false;
  2. writes `git config tgit.commitstagingsupport true|false` in the repository on a background
     thread, as `tgit.commitshowpatch` is written today; a failure is ignored;
  3. when turned on, shows the message box below unless the `HintStagingMode` setting is set;
  4. reloads the list. The reload sets the check marks as a first load does: from the index when
     the mode is on, from `SelectFilesForCommit` and the other rules when it is off. It does not
     ask the "No files were changed" question.
- The message box, shown with `msgbox::ask_async_with_check`: title "KoopaGit", the text of
  upstream's `IDS_TIPSTAGINGMODE` (RC:5221) word for word, one "OK" button and "Do not show
  again". Checking "Do not show again" stores 1 in the setting
  `HintStagingMode`, as `CMessageBox::ShowCheck` stores the button. It is also shown when the
  dialog starts with the mode on, as upstream's `PrepareStagingSupport` does at start.

Slint: `in-out property <bool> staging-support`, `callback staging-toggled()`.

### Layout

The row under the file list stays as it is today, without the "View Patch>>" link. A new row
under it holds:

- at the left, "Staging support (EXPERIMENTAL)";
- at the right end, the links: "View Patch>>" (or "Hide Patch<<") when the mode is off;
  "Partial Staging>>" and "Partial Unstaging>>" (or their "Hide" texts) when it is on.

Upstream stacks its check boxes in one column with the links in a column at the right; KoopaGit
has one row of check boxes, which has no room for a long check box and two links at the
dialog's 780 px width. The new row keeps the links together at the right, as upstream does.

### The list

`filelist::Item` gets `pub staging: Option<Staging>`: `None` outside staging mode. The Slint
`FileRow` gets `partial: bool`, set when `staging` is `Some(Partial)`.

`LoadRequest` gets `staging: bool`. When it is true, `load_items`:

- calls `repo.staged_paths(base, &[])` with `base = diff_base(has_head, amend_base)`, on the
  worker, after the status;
- sets each item's `staging` with `staging_state` (an unmerged row counts as conflicted) and its
  `checked` to `staging != NotStaged`. The pre-check rules (`SelectFilesForCommit`,
  `AutoSelectMissingFiles`, `DoNotAutoselectSubmodules`, unversioned never pre-checked) do not
  apply;
- on a failed `staged_paths`, every row is `NotStaged`.

A reload in staging mode does not keep the old marks (`keep_checks` is skipped): the index is
the truth.

Drawing (`common.slint`): a row with `partial` true shows its check box with a filled square in
place of the check mark, in the check box's accent colour, like upstream's grey square. The row
counts as checked for the statistics, the "Check:" link states and the OK button. `FileList` gets
`in property <bool> checks-enabled: true`; the commit dialog sets it false while the list loads
in staging mode and while a staging command runs. The rest of the list (selection, menus,
double-click) stays usable.

### Checking and unchecking rows

In staging mode, a check box click, Space and the "Check:" links all end in one place, the
batch `toggle_rows` of today, which then stages or unstages instead of only setting marks:

1. The target rows and the new mark are worked out as today: the clicked row, or every selected
   row when the clicked row is selected; the link's matching rows, with Shift for unchecking.
   A click on a partially staged row unchecks it (it shows as checked, so the click turns it
   off), as upstream's image rotation does. Space does the same.
2. The rows show the new mark at once (`Staged` or `NotStaged`).
3. On a background thread (`worker::background`), the dialog runs
   `stage_commands(rows, stage, base, has_head)` in order. The first failing command stops the
   batch.
4. In the same job it calls `staged_paths(base, paths)` for the rows' paths and old paths.
5. Back on the UI thread, each row gets its state and mark from that answer, so the list shows
   the real index. On a failure the notice bar shows "Error staging file" or "Error unstaging
   file:" and git's error text, as an error notice.
6. The patch pane, when open, asks for its patch again.

While a batch runs, `staging-busy` is true: the check boxes, the "Check:" links, the staging
check box and the pane's staging commands are disabled. F5 and the reloads asked by the other
check boxes wait: the last one asked starts when the batch ends. The status column, the line
counts and the group of a row do not change until the next reload, as upstream's hint says.

### Commit

In staging mode `try_commit` builds no index plan: no `commit::plan_index`, nothing before or
after `git commit`. The commands are the new-branch commands, when asked, then `git commit` as
today. The pre-commit hook gets the checked rows' paths: fully and partially staged rows.
"Message only" still adds `--allow-empty`; the commit takes the index as it is, as upstream's
does. The OK rule does not change: a partially staged row counts as checked. The reload after a
commit with ReCommit reads the staging states again.

### The patch pane in staging mode

Two links replace "View Patch>>":

| Link | Pane closed, or open in the other mode | Pane open in this mode |
|---|---|---|
| "Partial Staging>>" | Opens the pane in stage mode. Reads "Hide Staging<<". | Closes the pane. |
| "Partial Unstaging>>" | Opens the pane in unstage mode. Reads "Hide Unstaging<<". | Closes the pane. |

Opening and closing write `tgit.commitshowpatch` true or false, as "View Patch>>" does. When the
dialog starts with both `tgit.commitstagingsupport` and `tgit.commitshowpatch` true, the pane
opens in stage mode. Esc in the pane, with the find bar hidden, closes it. The pane's place,
width, splitter and find bar are those of #89.

Slint: `in-out property <int> patch-mode`: 0 for "View Patch", 1 for stage, 2 for unstage;
`callback partial-staging(int)` with 1 or 2.

What the pane shows in stage or unstage mode:

- The first selected row of the list, in list order. No row selected, or an unversioned or
  ignored row: the pane is empty and shows the placeholder "Select a file in the list.".
- Stage mode: `staging_diff_args(Stage, base)`, then `--` and the row's path and old path.
- Unstage mode: `staging_diff_args(Unstage, base)`, then `--` and the row's path and old path.
- `base` is `diff_base(has_head, amend_base(...))`, as for the rest of the dialog.
- The pane asks for a new patch on the same events as today (selection, check marks, list loads,
  opening), and after every stage or unstage.

The pane's staging commands are enabled when all of these hold:

- the row is not added, deleted, missing, unmerged, a directory (a submodule), unversioned or
  ignored (upstream's `EnableStaging` rule);
- in unstage mode, the row is not renamed or copied (Decision 10);
- the patch arrived complete: not cut at 256 KiB and not a git error;
- no request is pending and no staging command runs;
- at least one line is selected.

When a patch is cut at 256 KiB in stage or unstage mode, the cut note reads "[The patch is longer
than 256 KiB and was cut here. Use the check box to stage or unstage the whole file.]".

### Selecting lines

In stage and unstage mode the pane's lines can be selected. The selection is one range of lines,
from an anchor to an end:

- A click on a line sets the anchor and the end to that line.
- Shift+click sets the end.
- Shift+Up and Shift+Down move the end by one line and scroll it into view. Up, Down and the other
  scroll keys still scroll.
- A right-click on a line outside the selection selects that line first.
- Selected lines have a `Theme.selection` background across the row, drawn under the text and
  over the line kind's colour. The find match is drawn on top, as today.
- A new patch clears the selection.

In "View Patch" mode (and in Changed Files) nothing is selectable and nothing changes.

### Running a staging command

The pane gets a strip at its top, shown only in stage and unstage mode, on
`Theme.diff-toolbar-bg`, with:

- the mode's title, upstream's window caption: "View Patch - index to working tree" or
  "View Patch - HEAD to index";
- two buttons: "Stage selected lines" and "Stage selected hunks", or "Unstage selected lines"
  and "Unstage selected hunks".

A right-click in the pane shows a context menu with the same two items, enabled the same way.

Running one:

1. Rust takes the pane's patch lines (the `Patch` parsed from the bytes it shows) and the
   selection, sorted so that `first <= last`.
2. It calls `hunks_patch` or `lines_patch` with the mode's direction. On `None`, the notice bar
   shows the error "Invalid selection.\n\nSelect at least one added or removed line." and
   nothing runs.
3. On a background thread it runs `git apply --cached` (stage) or `git apply --cached -R`
   (unstage) with the patch on standard input, then `staged_paths(base, paths)` for the row.
4. Back on the UI thread: on a git failure, the notice bar shows git's error text as an error.
   The row's state and mark come from `staged_paths` in every case. The pane asks for its patch
   again and keeps its scroll position (kept within the new patch's length).

While it runs, `staging-busy` is true, as for a check box batch.

### Shared pane changes: `patchpane.slint` and `patchpane.rs`

`PatchPane` gets:

- `staging: int`: 0 off, 1 stage, 2 unstage. The strip and the selection exist only when it is
  not 0.
- `staging-enabled: bool`: set by the dialog from the rule above, without the selection part.
- `sel-anchor: int` and `sel-end: int`, -1 for no selection.
- `callback stage(bool)`: true for hunks, false for lines.

`PatchPaneCtl`:

- The worker keeps the bytes (`Capped.bytes`) and the pane builds its lines with
  `textfile::split_lines`. A line's shown text is `diff::display_line` of its decoded `text`,
  and its kind is `viewers::udiff_kind` of it, so Changed Files and "View Patch" look as today.
- It stores the last patch's `Patch`, whether it was complete, and whether a request is pending.
- `PatchReq` gets `cut_note: &'static str`: the note added when the patch is cut.
- New methods: `set_staging(mode)`, `on_stage(handler)`, `patch_for_staging() ->
  Option<(Rc<Patch>, usize, usize)>` (the patch and the sorted selection; `None` when the patch
  is cut, failed or pending, or nothing is selected), and `request_keeping_scroll(make)`.

## Part 3: Divergences

`docs/divergences.md` gets these rows, in the "Branch, stash, rebase and file operations" table
next to "Commit: View Patch":

- **Commit: Partial Staging window.** TortoiseGit: a separate window with a menu bar ("&Staging",
  "&Unstaging") and the caption naming the mode; a text selection in Scintilla. KoopaGit: the
  patch pane of "View Patch", with a strip at its top that shows the caption's text and the two
  commands as buttons, and a context menu; lines are selected with click, Shift+click and
  Shift+Up/Down; the commands have no access keys. Reason: the pane is inside the Commit window
  (Decision 1 of #89), and Alt+L is "Amend Last Commit" there.
- **Commit: staging the selected lines.** TortoiseGit: a single-line file or an empty file cannot
  be staged in parts ("Invalid selection..."); a "No newline at end of file" line is kept or
  dropped by its own position in the selection; lines are split at CR as well as LF. KoopaGit:
  hunk headers with or without counts and empty files work, so the error says only "Select at
  least one added or removed line."; a "No newline" line goes with the line above it; lines end
  only at LF, so a lone CR stays inside its line; the new start of each written hunk is
  recomputed. Reason: these upstream rules write patches that git refuses or that stage a newline
  the working tree does not have.
- **Commit: unstaging while amending.** TortoiseGit: unchecking a row resets it to `HEAD`, also
  while amending against `HEAD~1`. KoopaGit: it resets to the list's base, `HEAD~1` while amending
  without "Show diff to last commit". Reason: with `HEAD`, a row of the last commit stays staged
  against `HEAD~1`, so the check box clears and the next reload checks it again.
- **Commit: renamed files in Partial Unstaging.** TortoiseGit: enabled. KoopaGit: disabled; the
  check box unstages the whole file. Reason: the patch of a staged rename holds the rename, and
  applying part of it in reverse also undoes the rename.
- **Commit: row state after a stage or unstage.** TortoiseGit: set from what was done (from
  whether the patch was the whole diff). KoopaGit: read again from git for the rows touched.
  Reason: the guess is wrong when a hunk command leaves nothing staged or makes a partial row
  fully staged.
- **Commit: the staging patch.** TortoiseGit: `git diff` with the user's diff config. KoopaGit:
  three context lines, `a/` and `b/` prefixes, no textconv and no external diff, whatever the
  config says; no temporary file. Reason: `git apply` must be able to take the patch back.

## Tests

Unit tests in `koopagit-core`:

- `textfile::split_lines` round-trips CRLF, lone CR, invalid UTF-8, NUL bytes and no final
  newline, and decodes each line for display.
- `staging::Patch::parse`: kinds of every line of a two-file patch; hunks with and without
  counts; markers after `-`, `+` and context lines; a hunk followed by the next file's `diff`
  line; a patch with no hunk (a binary file) has no hunks.
- `hunks_patch`:
  - a selection inside the second of two hunks writes the header and that hunk, with its new
    start moved by the first hunk's change;
  - a selection over both writes the patch unchanged, byte for byte;
  - a selection only in the file header writes nothing.
- `lines_patch`, each for `Stage` and `Unstage`:
  - context lines are kept and counts rewritten;
  - an added-only hunk with one of three `+` lines selected;
  - a removed-only hunk with one of three `-` lines selected;
  - a selection of only context lines writes nothing;
  - the last line without a newline: the marker follows a kept line, follows a line turned into
    context, and is dropped with a dropped line;
  - a CRLF file: the output keeps every `\r\n` and the hunk header keeps its own terminator;
  - a line with Windows-1252 bytes comes back byte for byte;
  - a single-line file (`@@ -1 +1 @@`) and an empty old file (`@@ -0,0 +1,2 @@`);
  - two hunks where the first has no selected line: only the second is written, with its new
    start recomputed.
- `staging_state`: all four cases, and a conflicted path.
- `stage_commands`: stage; unstage of an added, a modified, a deleted, a renamed and an
  unversioned row; no HEAD; `HEAD~1` as base; the order `rm` then `reset`.
- `staging_diff_args` and `apply_args`.
- On a scratch repository (`tempfile`, the git CLI): a file with two hunks far apart; parse
  `git diff` with `staging_diff_args(Stage, "HEAD")`, select a line of the first hunk,
  `hunks_patch`, apply with `apply_args(Stage)`. Then `git diff --cached` holds only the first
  hunk, `git diff` only the second, and `staged_paths` reports the file in both sets. Then
  unstage it again from `git diff --cached` with `lines_patch(.., Unstage)` and `-R`, and the
  index equals `HEAD`. The same with a CRLF file and `core.autocrlf` false, comparing the index
  blob's bytes with the expected bytes.

Unit tests in `koopagit-dialogs`:

- `load_items` with `staging` true: marks and states from the index, the pre-check rules
  ignored, an unmerged row not staged.
- The pane's enable rule for each row kind and mode.
- `patch_for_staging` sorts a selection made upwards.

Slint tests (`crates/koopagit-dialogs/tests/keyboard_patch.rs` and `commit_layout.rs`):

- With `staging-support` true, "View Patch>>" is gone and both partial links are there; with
  `patch-visible` and `patch-mode` 1 the first reads "Hide Staging<<".
- A click on the check box of a `FileRow` with `partial` true calls `row-toggled` with false.
- In the pane with `staging` 1: a click and a Shift+click set `sel-anchor` and `sel-end`;
  Shift+Down moves `sel-end`; the strip's buttons call `stage(false)` and `stage(true)`; they are
  disabled with no selection or with `staging-enabled` false.
- With `staging` 0, a click selects nothing.

A live test (`crates/koopagit-dialogs/tests/commit_staging_live.rs`, in the pattern of
`commit_patch_live.rs`): a temporary repository with one committed file changed in two places
and `tgit.commitstagingsupport` true. Open the Commit dialog, select the row, open
"Partial Staging>>", select a line in the first hunk, run "Stage selected hunks". Wait until the
row is partial and `git diff --cached` holds one hunk.

## To-dos

None.

## Decisions

### Decision 1: Where do the hunk and line rules live, and on what text?

- **A `koopagit_core::staging` module that works on the diff's bytes, split by
  `textfile::split_lines`.** Pure functions, tested without a GUI; no byte is decoded and
  encoded again.
- **Port upstream's code into the dialog, on the pane's decoded text.** A lossy decode of a
  non-UTF-8 file would stage changed bytes.

**Recommended:** a core module on the diff's bytes.
**Chosen:** a core module on the diff's bytes.
**Why:** the issue asks for pure core logic with unit tests and warns that a lossy decode
corrupts the index. The architecture rules keep git logic out of the GUI crate.

### Decision 2: How does the user pick what to stage?

- **A range of lines, selected with click, Shift+click and Shift+Up/Down. "Hunks" takes every
  hunk the range touches; "lines" takes the selected `+` and `-` lines.** Upstream's model on its
  Scintilla selection.
- **A check box per hunk and per line.** A different way of working from upstream's.

**Recommended:** a range of lines with upstream's two commands.
**Chosen:** a range of lines with upstream's two commands.
**Why:** it is upstream's workflow and command set. The pane is a list of lines, so a line range
is the selection it can show.

### Decision 3: Where are the stage and unstage commands?

- **A strip at the top of the pane with two buttons, and the same two items in the pane's
  context menu.** The strip also shows the window caption's text, so the mode is visible.
- **Only the context menu.** Upstream also has the menu bar; with no visible command, users would
  not find the feature.
- **A separate window with a menu bar, as upstream.** Ruled out by #89's Decision 1 for the same
  reasons: Wayland gives no window positions.

**Recommended:** a strip with buttons, plus the context menu.
**Chosen:** a strip with buttons, plus the context menu.
**Why:** it keeps upstream's two places for the commands (menu bar and context menu) inside the
pane. It is recorded as a divergence.

### Decision 4: Where do the staging check box and the two links go?

- **A new row under the row of check boxes: the staging check box at the left, the links
  ("View Patch>>", or the two partial links) at the right.** The row of today loses only its
  link.
- **Into the row of today.** It is already full at the dialog's 780 px width; a long check box
  and a second link would push its minimum width past the window.

**Recommended:** a new row.
**Chosen:** a new row.
**Why:** upstream also stacks these controls in two columns under the list, with the links
together at the right. The new row keeps that grouping without widening the dialog.

### Decision 5: What does a click on a partially staged row do?

- **Unstage the whole file, as upstream.** The box shows as checked with a square; a click turns
  it off.
- **Stage the whole file.** What some other Git tools do.

**Recommended:** unstage, as upstream.
**Chosen:** unstage, as upstream.
**Why:** TortoiseGit is the spec. Its three-state image rotates from indeterminate to unchecked,
and its documentation of the keys (`spec-keyboard.md`) says the same for Space.

### Decision 6: How does a row learn its new state after a stage or unstage?

- **Read the touched rows' state from git after the command (`staged_paths`), and leave the
  rest of the list until F5.** Two quick git commands for a few paths.
- **Set it from what was done, as upstream.** Wrong when a hunk command leaves the file fully
  staged or not staged at all.
- **Reload the whole list after every command.** Correct, but the list shows "Please wait..."
  after every click, and the selection and scroll position move.

**Recommended:** read the touched rows' state from git.
**Chosen:** read the touched rows' state from git.
**Why:** the check boxes must show the real index (item 1 of the issue), and a full reload on
every click makes the list flicker. The status column waits for F5, as upstream's hint says.

### Decision 7: What does unchecking reset to while amending?

- **The list's base: `HEAD~1` while amending without "Show diff to last commit", else `HEAD`.**
  The same base as the list, the diffs and the index preparation of #89.
- **Always `HEAD`, as upstream.** A file of the last commit then stays staged against `HEAD~1`;
  the check box clears and the next reload checks it again.

**Recommended:** the list's base.
**Chosen:** the list's base.
**Why:** #89's rule is one base for everything the dialog shows and does. Upstream's choice makes
the check box disagree with the index, so this is recorded as a divergence.

### Decision 8: How are a partially staged file's staged and unstaged diffs shown?

- **By the two pane modes: "Partial Staging>>" shows index to working tree, and
  "Partial Unstaging>>" shows HEAD to index.** Double-click and the list menu's diffs stay as
  today.
- **Add staged and unstaged entries to the list's diff menu.** Upstream has none; it would be an
  addition.

**Recommended:** the two pane modes.
**Chosen:** the two pane modes.
**Why:** item 4 of the issue says "as upstream", and upstream's list control has no
staging-aware diff action. Its only separate views are the two patch window modes.

### Decision 9: Where do the staging git commands run?

- **On a background thread, one batch at a time, with the check boxes and commands disabled
  while it runs.** A "Check: All" on thousands of files does not freeze the dialog, and the
  order of batches is kept.
- **On the UI thread, as upstream.** Simple, but a large batch freezes the window.

**Recommended:** a background thread with one batch at a time.
**Chosen:** a background thread with one batch at a time.
**Why:** every git call in the KoopaGit dialogs runs off the UI thread. Disabling the controls
during a batch keeps batches in order without a queue, and holding back F5 until it ends keeps a
reload from reading a half-done index.

### Decision 10: Can the hunks of a renamed file be unstaged?

- **No: Partial Unstaging is disabled for renamed and copied rows; staging their working tree
  changes stays allowed.** The check box still unstages the whole file.
- **Yes, as upstream.** The HEAD-to-index patch of a rename holds the rename, and a partial
  reverse apply also renames the file back.

**Recommended:** no, for unstaging only.
**Chosen:** no, for unstaging only.
**Why:** the index to working tree patch of a renamed file has no rename in it, so staging is
safe. The reverse of a rename patch is not, and the result would differ from what the user
selected.

### Decision 11: How is the staging patch made safe to apply?

- **Fixed diff options: three context lines, `a/` and `b/` prefixes, no textconv, no external
  diff, `diff.suppressBlankEmpty` off, paths from the root.** The same patch whatever the user's
  config says.
- **Plain `git diff`, as upstream.** With `diff.noprefix`, `diff.context=0` or a textconv driver,
  `git apply` refuses the patch or stages the converted text.

**Recommended:** fixed diff options.
**Chosen:** fixed diff options.
**Why:** a patch that `git apply` cannot take back makes the feature fail for those users, and a
textconv patch would put converted text into the index.
