# Commit dialog: "View Patch>>" pane and "Show diff to last commit" in amend mode

Issue: #89

## Goal

The Commit dialog shows what is about to be committed, as TortoiseGit does
(`docs/spec/spec-dialogs.md` §2.1 items 6 and 19, `docs/spec/spec-keyboard.md` §3.11):

1. A "View Patch>>" link in the Commit dialog opens a patch pane beside the dialog's controls. The
   pane shows the unified diff of the selected rows, or of the checked rows when no row is
   selected. It is coloured like KoopaGitUDiff, follows the selection, is loaded off the UI thread
   and stops at 256 KiB, like the Changed Files patch pane.
2. The link reads "Hide Patch<<" while the pane is open. Opening and closing the pane writes git
   config `tgit.commitshowpatch`, and the dialog opens the pane on start when that value is true.
3. The pane has upstream's find bar and its keys: Ctrl+F, F3 / Alt+N, Shift+F3 / Alt+P and Esc.
   The Changed Files dialog's "View Patch>>" pane becomes the same component, so it gets the
   colours and the find bar too.
4. In amend mode a "Show diff to last commit" check box appears under "Amend Last Commit". It
   switches the list, the line counts, the diffs, the patch and the index preparation between
   "against `HEAD~1`" (off, the default) and "against `HEAD`" (on).

Keyboard tests cover the find bar keys in both dialogs.

Out of scope:

- Staging support (`tgit.commitstagingsupport`) and its "Partial Staging>>" links. KoopaGit has no
  staging mode yet.
- The Log dialog's "View Patch" (`tgit.logshowpatch`). The Log shows a diff pane of its own.
- A find bar in KoopaGitUDiff. The viewer keeps its own keys.

Upstream references are to `src/TortoiseProc/CommitDlg.cpp` and
`src/TortoiseProc/PatchViewDlg.cpp` at TortoiseGit `master`, read on 2026-12-10. The KoopaGit code sits in
`crates/koopagit-dialogs/src/commit.rs`, `filediff.rs`, `filelist_actions.rs`, `viewers.rs`
(`udiff_kind`) and `crates/koopagit-ui/ui/commit.slint`, `filediff.slint`.

## Part 1: The shared patch pane

### Slint: `crates/koopagit-ui/ui/patchpane.slint`

A new file, in the same pattern as `diffpane.slint`: one `export global PatchPane` that holds the
pane's state, and one `export component PatchPaneView` that draws it. Each window that uses the
view has its own `PatchPane` global, so Rust code is generic over the window, like
`crate::diffpane`.

`PatchPane` holds:

- `lines: [UDiffLine]`: the patch, one entry per line. `UDiffLine` moves from `viewers.slint` to
  `patchpane.slint`, and `viewers.slint` imports and re-exports it, so KoopaGitUDiff keeps it.
- `placeholder: string`: text shown centred instead of the lines when non-empty.
- `font-family` and `font-size`: from the KoopaGitUDiff font settings, `UDiffFontName` and
  `UDiffFontSize` (defaults "Cascadia Code", 13).
- `find-visible: bool`, `find-text: string`, `match-case: bool`.
- `match-line: int` (-1 for none), `match-col: int` and `match-len: int`, in characters of the
  line's display text.
- `not-found: bool`: the last search found nothing.
- `scroll-y: length`: set from Rust to bring the match into view.
- callbacks `find(bool)` (true for next, false for previous), `find-edited()` and `close()`.

`PatchPaneView` is a `FocusScope` that takes focus when clicked. It contains, top to bottom:

1. The lines, in a `ListView` on `Theme.diff-bg`. Each row is drawn as KoopaGitUDiff draws it
   today: the same background per line kind (`ViewerStyle.added-bg`, `ViewerStyle.removed-bg`,
   `Theme.diff-fold-bg`, `Theme.diff-header`), the same text colours and the same bold header and
   command lines. The row of the current match has a `Theme.selection` rectangle behind the
   matched characters. Its x is `match-col` times the width of one character of the pane font,
   measured as `DiffPaneView` measures it, and its width is `match-len` characters.
2. The find bar, shown only while `find-visible` is true, at the bottom of the pane. It holds a
   `LineEdit` bound to `find-text`, the buttons "< Previous" and "Next >", and a "Match case"
   check box. The edit shows `Theme.failure` as its border colour while `not-found` is true.

Keys, handled by the view while the focus is inside it (the list or the find bar):

| Key | Action |
|---|---|
| Ctrl+F | Shows the find bar, focuses the edit and selects its text. |
| F3, Alt+N | Find next. With an empty `find-text`, shows the find bar instead. |
| Shift+F3, Alt+P | Find previous. With an empty `find-text`, shows the find bar instead. |
| Esc | Hides the find bar when it is shown and focuses the list. Otherwise calls `close()`. |
| Alt+C | Toggles "Match case" and searches again from the current match. |
| Enter in the find edit | Nothing (upstream's `CFindBar::OnOK` is empty). |
| Up, Down, PgUp, PgDn, Home, End | Scroll the lines, as KoopaGitUDiff does (`ViewerKeys.scrolls`). |

Alt+N, Alt+P and Alt+C are access keys of the find bar's captions ("&Next >", "< &Previous",
"Match &case") and accelerators of the patch window upstream. They follow
`KeyboardPrefs.access-keys`, so they are off on macOS, like every other Alt key in KoopaGit. F3,
Shift+F3, Ctrl+F and Esc work on every platform. On macOS Ctrl is ⌘, as in the rest of the
viewers (`ViewerKeys.chord`).

`PatchPaneView` exposes `out property <bool> focused`: true while the focus is inside it. The
Commit dialog uses it in Part 2.

`dialogs.slint` exports `PatchPane` and `PatchPaneView`, so the tests can drive them.

### Rust: `crates/koopagit-dialogs/src/patchpane.rs`

A new module, generic over the window like `diffpane.rs` (`where C: ComponentHandle, for<'a>
PatchPane<'a>: slint::Global<'a, C>`). It takes over from `filediff.rs`:

- `PATCH_CAP` (256 KiB), `PATCH_CUT_NOTE` and `PATCH_DELAY` (100 ms), unchanged.
- `PatchReq`, changed to `{ args: Vec<String>, paths: Vec<String> }`. `args` is the `git` command
  line without its paths and without `--`. `patch_text` runs `args`, then `--`, then each chunk of
  `paths` (`listops::path_chunks` with `listops::PATH_BUDGET`). It joins the chunks and stops at
  the cap with the cut note, as today. With no paths it runs `args` and `--` once.
- `pub struct PatchPaneCtl`: owns a `LatestWorker` (the newest request wins) and the 100 ms
  single-shot timer. `PatchPaneCtl::new(c: &C, settings: &Settings)` sets the font and wires the
  global's callbacks. Its methods:
  - `request(&self, make: impl Fn() -> Option<PatchReq>)`: restarts the timer. When the timer
    fires it calls `make`. `None` cancels the worker and clears the lines; `Some` submits the
    request. The dialog calls this after a selection, a check mark or the list changes, and when
    the pane opens.
  - `clear(&self)`: cancels the worker and empties the lines, the match and `not-found`.
- When the worker's text arrives, the lines model is rebuilt: each line of the text becomes a
  `UDiffLine` with `koopagit_core::diff::display_line` as its text and
  `crate::viewers::udiff_kind` as its kind. The match resets to none, the view scrolls to the top,
  and `find-text` and the find bar's visibility stay as they are.
- While a request runs, the old lines stay. Git's error text is shown as the lines, as today.

Find, as a pure function tested on its own:

```rust
pub fn find_match(
    lines: &[String],
    needle: &str,
    match_case: bool,
    from: Option<(usize, usize)>,
    forward: bool,
) -> Option<(usize, usize, usize)>
```

It returns the line, the character column and the length in characters of the next match after
`from` (forward) or the previous match before `from` (backward), on the lines' display text.
`from` is the start of the current match; `None` searches from the top (forward) or from the end
(backward). A plain substring search, not a regular expression. `match_case` false compares the
lowercase forms of both. A match never spans two lines. The search does not wrap around: a
forward search stops at the last line and a backward search at the first, as upstream's
`CPatchViewDlg` search stops at the document's end or start. With no match in that range, or an
empty needle, it returns `None`.

Wiring of the global's callbacks:

- `find-edited()`: searches forward from the start of the current match (so the match grows as
  the user types, the incremental search of the upstream find bar). With no current match it
  searches from the top.
- `find(true)` / `find(false)`: searches forward from the current match's start plus one
  character, or backward from the current match's start.
- On a match, `match-line`, `match-col` and `match-len` are set, `not-found` is false, and
  `scroll-y` moves so the match line is visible. When it is already visible the view does not
  move. On no match, the current match stays and `not-found` is true. Upstream flashes the window
  instead; the red border is KoopaGit's sign for the same thing.
- `close()`: calls the dialog's own "hide the pane" handler, given to `PatchPaneCtl::new`.

`filediff.rs` keeps `patch_args` and `patch_paths`. It builds a `PatchReq` from them (the args
for "no paths" when no row is selected, which adds `--stat -p` as today), and uses
`PatchPaneCtl` in place of its own worker and timer. The `patch-text` property and the
`TextEdit` go away from `filediff.slint`. The tests `patch_arguments` and
`patch_text_in_chunks_stays_within_the_cap` move with the code they test.

### Changed Files

The pane keeps its place: under the file list, in the list column, above the "View Patch>>"
link. It is now a `PatchPaneView` with `vertical-stretch: 2`. Clicking the link, or Esc in the
pane with the find bar hidden, hides the pane and focuses the file list. The dialog's Esc outside
the pane still closes the dialog.

## Part 2: The Commit dialog's patch pane

### Layout

The Commit window's body becomes two columns while the pane is open:

- On the left, every control the dialog has today, unchanged.
- A `Splitter`, as in Changed Files.
- On the right, the `PatchPaneView`, the full height of the body, from the "Commit to:" row to the
  Commit / Cancel / Help buttons.

The window does not change its size when the pane opens. The left column keeps at least its
current minimum width (560 px), and the pane at least 300 px. The pane's width is remembered with
the window, as the window extra `PatchDlgWidth` (default 480 px), the way Changed Files remembers
`ListWidth`. Upstream remembers its patch window's width under the same name.

The "View Patch>>" link sits at the right end of the row of check boxes under the file list,
after "Message only", where upstream places it (item 19). It reads "Hide Patch<<" while the pane
is open.

### What the pane shows

Upstream's `CCommitDlg::FillPatchView`, in KoopaGit's words:

- The rows: the selected rows of the file list. When no row is selected, the checked rows.
  Upstream shows only the selected rows and an empty view when none is selected; the checked
  rows are the issue's addition (Decision 4), recorded as a divergence.
- Unversioned rows are left out. When no row is left, the pane is empty.
- The paths: each row's path, and its old path when it is a rename.
- The command: `git diff --no-color -M <base> -- <paths>`, which compares the working tree with
  `base`, so staged and unstaged changes both show. Upstream runs `git diff <base> -- <path>` per
  row; one command with `-M` gives the same text for a rename and runs once per chunk of paths. `base` is:
  - `HEAD~1` while amending with "Show diff to last commit" off,
  - `HEAD` otherwise,
  - the empty tree (`4b825dc642cb6eb9a060e54bf8d69288fbee4904`) when the repository has no commit
    yet.
- A pure function `commit_patch_args(base: &str) -> Vec<String>` returns
  `["diff", "--no-color", "-M", base]`, and `commit_patch_paths(items: &[Item]) -> Vec<String>`
  returns the paths. Both are tested.

The pane asks for a new patch (through `PatchPaneCtl::request`, so 100 ms after the last change):

- when the set of selected rows changes. `FileListMenu` gets a `set_on_selection` hook that fires
  when the set of selected rows changes, as the Changed Files menu has today;
- when a check mark changes, by a click, Space, the "Check:" links or a list action;
- when a list load finishes (F5, "Show Unversioned Files", "Show Whole Project", the amend toggle,
  "Show diff to last commit", and the reload after a commit with ReCommit);
- when the pane opens.

While the pane is hidden, nothing is requested. Upstream refills only on a selection change and
when the pane opens, so its pane can show a stale patch after F5 or the amend toggles; KoopaGit
refills on those too.

### Remembered state

- On start, the dialog reads `git config --bool --get tgit.commitshowpatch` in the repository. When
  it is `true`, the pane is open from the start.
- Opening the pane with the link runs `git config tgit.commitshowpatch true` when the value is not
  already true. Closing it, with the link or with Esc in the pane, runs
  `git config tgit.commitshowpatch false`. This is what upstream's `CreatePatchViewDlg` and
  `DestroyPatchViewDlgIfOpen` do. Both write the
  repository's own config (`.git/config`), as upstream's `SetConfigValue` does by default. Both run
  on a background thread; a failure is ignored, and the pane still opens or closes.

### Keys

The find bar keys of Part 1 work while the focus is in the pane. Two of them meet Commit keys:

- Alt+N is also "&None" of the "Check:" links. The dialog's capture handler checks Alt+A and
  Alt+N before any control sees them. It now leaves Alt+N to the pane while `PatchPaneView.focused`
  is true.
- Alt+P is also "Commit && &Push". The pane handles Alt+P before the dialog's access keys see it,
  because the pane is focused and the access keys run when a key is not taken.
- Esc in the pane hides the find bar, or closes the pane. It does not cancel the dialog. Esc
  anywhere else still cancels the dialog.
- Ctrl+Enter, F5 and the other Commit keys work from the pane as from any other control.

Upstream's patch view is its own window, so these keys never meet there.

## Part 3: "Show diff to last commit"

### The check box

- A `CheckBox` "Show diff to last commit", in the row of "Amend Last Commit", right after it.
  It exists only while "Amend Last Commit" is checked (item 6: "Hidden until amend is checked").
- It is disabled when HEAD has no parent (the first commit), and then it is checked whenever amend
  is on. Whether HEAD has a parent is read with `git rev-parse --verify --quiet HEAD~1` on every
  list load, on the worker (`Loaded.has_parent`), because a commit with ReCommit can give HEAD a
  parent while the dialog stays open. Until the first load ends, the box counts as having no
  parent.
- It starts unchecked when HEAD has a parent. Its value is not remembered between runs.
- Unchecking "Amend Last Commit" hides it and keeps its value for the next time amend is checked.
- Toggling it reloads the list (`refresh`), which then refreshes the patch.

Slint property: `in-out property <bool> amend-diff-last`, and `in property <bool>
amend-diff-last-enabled`. Callback: `amend-diff-toggled()`.

### What it switches

One rule decides the base everywhere: `amend_base = amend && !amend_diff_last`. A helper
`fn diff_base(has_head: bool, amend_base: bool) -> &'static str` returns `HEAD~1` when
`amend_base`, `HEAD` when there is a HEAD, and the empty tree otherwise.

| Place | Today while amending | With "Show diff to last commit" on |
|---|---|---|
| The list (`load_items`) | The status plus every file of HEAD (`git diff-tree ... HEAD`). | The status only, as without amend. |
| Line counts (`repo.numstat`) | Against `HEAD~1`. | Against `HEAD`. |
| Double-click and the list menu's diffs and reverts (`FileListEnv.amend`) | Against `HEAD~1`. | Against `HEAD`. |
| The patch pane | Against `HEAD~1`. | Against `HEAD`. |
| Index preparation (`commit::plan_index`'s `amend_base`) | Resets to `HEAD~1`. | Resets to `HEAD`. |
| The OK rule (`commit::can_commit`'s `amend_diff_last`) | `false` (hard-coded today). | `true`, so a message-only amend is allowed with nothing checked. |

`LoadRequest.amend` is renamed `amend_base` and set from the rule. `FileListMenu::set_amend`
receives `amend_base`. The commit itself still passes `--amend` whenever "Amend Last Commit" is
checked, and the amend message, author and date handling does not change.

## Part 4: Divergences

`docs/divergences.md` gets these changes:

- The row "Compare Revisions (Changed Files): patch, Revert and Export" says the patch pane is
  inside the dialog, under the file list, coloured like KoopaGitUDiff, with a find bar.
- A new row "Commit: View Patch" in the dialogs table. TortoiseGit: a separate patch window docked
  to the right of the dialog that moves with it. KoopaGit: a pane inside the Commit window, to the
  right of the controls, with a splitter; its width is remembered with the window. Reason: Slint
  cannot place one window beside another on every platform (Wayland gives no window positions).
  The same row says that with no row selected the pane shows the checked rows, where upstream
  shows nothing, and that the pane also refills after F5 and the amend check boxes.
- A new row "Patch view find bar" in the Keyboard table. TortoiseGit: Ctrl+F prefills the find
  edit with the text selected in the patch. KoopaGit: the pane has no text selection, so Ctrl+F
  keeps the last search text and selects it. No match turns the edit's border red instead of
  flashing the window. The keys work while the focus is in the pane, and Esc there closes the pane
  instead of the patch window. Reason: the pane is part of the dialog's window, and Slint has no
  window flash.

## Tests

Unit tests (`patchpane.rs`, `commit.rs`, `filediff.rs`):

- `find_match`: forward and backward, no wrap-around at either end, match case on and off, an empty
  needle, no match, a needle that occurs twice on one line, columns in characters on a line with
  non-ASCII text.
- `patch_text`: the chunking and the cap test, moved from `filediff.rs`, with the new `PatchReq`.
- `commit_patch_paths`: selected rows win over checked rows; checked rows when none is selected;
  unversioned rows are left out; a rename adds its old path.
- `diff_base`: the three cases.
- `load_items` with `amend_base` false lists only the status while amending.
- `can_commit` is called with `amend && amend_diff_last`.

Slint tests (a new `crates/koopagit-dialogs/tests/keyboard_patch.rs`), each run on a shown
`CommitDialog` and on a shown `FileDiffDialog` with the pane open and a few lines set:

- Ctrl+F in the pane shows the find bar; Esc hides it; a second Esc calls `close()`.
- F3 and Alt+N call `find(true)`; Shift+F3 and Alt+P call `find(false)`.
- With an empty find text, F3 shows the find bar.
- In the Commit dialog, Alt+N in the pane does not call `check-links`, Alt+P does not call
  `commit()`, and Esc in the pane does not call `cancel()`.
- In the Commit dialog, "Show diff to last commit" is not in the dialog until `amend` is true.

A live test with a temporary repository (`commit_patch_live` in the same file, in the pattern of
`compare_live.rs`): open the Commit dialog's pane, select one modified file, and wait until the
pane's lines hold that file's `diff --git` header.

## To-dos

None.

## Decisions

### Decision 1: Where does the Commit dialog's patch view live?

- **A pane inside the Commit window, to the right of the controls, with a splitter.** Works the
  same on every platform; the width is remembered with the window.
- **A separate window docked beside the Commit window, as upstream.** Slint cannot place a window
  next to another on Wayland, and keeping two windows together on move and resize needs
  per-platform code.
- **A pane under the file list, as in Changed Files.** The Commit window is already tall: the
  message editor and the list share its height.

**Recommended:** a pane inside the Commit window, to the right of the controls.
**Chosen:** a pane inside the Commit window, to the right of the controls.
**Why:** it keeps upstream's arrangement (the patch beside the whole dialog) without a second
window, and it is recorded as a divergence.

### Decision 2: What is the shared component?

- **A Slint global `PatchPane` plus a `PatchPaneView` component, driven by one Rust module
  generic over the window.** The same pattern as the shared diff pane (`diffpane.slint`,
  `diffpane.rs`).
- **The same properties copied into each dialog, with Rust code per dialog.** Two copies of the
  find logic and the worker wiring.

**Recommended:** a global plus a view, with one generic Rust module.
**Chosen:** a global plus a view, with one generic Rust module.
**Why:** the issue asks for one component used by both dialogs, and the diff pane already shows
how to do it in this code base.

### Decision 3: How is the patch drawn?

- **A list of coloured lines, as KoopaGitUDiff draws them.** Uses `udiff_kind` and the viewer's
  colours; the find match is drawn as a rectangle behind the characters.
- **The read-only `TextEdit` Changed Files uses today.** It has a text selection, but Slint's
  `TextEdit` cannot colour lines.

**Recommended:** a list of coloured lines.
**Chosen:** a list of coloured lines.
**Why:** the issue asks for the KoopaGitUDiff colours, and a `ListView` only builds the rows on
screen, so a 256 KiB patch stays cheap to show.

### Decision 4: Which rows does the Commit patch show?

- **The selected rows, or the checked rows when none is selected.** As the issue states.
- **Only the selected rows; nothing when none is selected.**

**Recommended:** the selected rows, or the checked rows when none is selected.
**Chosen:** the selected rows, or the checked rows when none is selected.
**Why:** the issue asks for it, and an empty pane on open, before anything is selected, tells the
user nothing. Upstream shows only the selected rows, so this is recorded as a divergence.

### Decision 5: How does the find bar search?

- **A plain, incremental substring search over the lines' display text, with Match case, that
  stops at the end or the start.** A pure Rust function, tested on its own.
- **The same search, wrapping around at the end.** Handy, but upstream's patch view does not wrap.
- **A regular expression search.** Upstream's find bar has no regular expression option.

**Recommended:** a plain incremental substring search that stops at the end or the start.
**Chosen:** a plain incremental substring search that stops at the end or the start.
**Why:** it matches upstream's `CPatchViewDlg` search: "Match case" is its only option, and it
searches from the current match to the document's end (or start) without wrapping.

### Decision 6: Where do the find bar keys work?

- **While the focus is inside the pane.** Alt+N and Alt+P give way to the pane there, and the
  Commit dialog keeps them everywhere else.
- **Everywhere in the dialog while the pane is open.** Alt+N ("&None") and Alt+P ("Commit &&
  &Push") would stop working in the Commit dialog while the pane is open.

**Recommended:** while the focus is inside the pane.
**Chosen:** while the focus is inside the pane.
**Why:** upstream's keys belong to the patch window, which must be active for them to work. Focus
inside the pane is the same rule for an inline pane.

### Decision 7: How is the pane's open state remembered?

- **Git config `tgit.commitshowpatch`, written when the pane opens or closes, read on start.** As
  upstream.
- **A KoopaGit window extra, like the pane width.**

**Recommended:** git config `tgit.commitshowpatch`.
**Chosen:** git config `tgit.commitshowpatch`.
**Why:** the issue asks for upstream's behaviour, and the CLAUDE.md rule keeps upstream's setting
names.

### Decision 8: What does "Show diff to last commit" switch?

- **Every place that picks `HEAD~1` while amending: the list, the line counts, the file diffs,
  the patch, the index preparation and the OK rule.** One rule, `amend && !amend_diff_last`.
- **Only the list and the diffs.** The index preparation would then reset unchecked files to
  `HEAD~1` while the list shows changes against `HEAD`.

**Recommended:** every place, through one rule.
**Chosen:** every place, through one rule.
**Why:** upstream uses the same flag for the list, the diffs and the reset base
(`spec-dialogs.md` §2.1, "Index preparation"), and a split would commit something other than what
the list shows.
