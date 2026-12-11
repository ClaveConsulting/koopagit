# Conflict editor: the three-way view from BASE / MINE / THEIRS, with an editable merged pane

Issue: #102

## Goal

KoopaGitMerge's conflict editor works on the three input files, as TortoiseGitMerge does:

1. With `/base /mine /theirs` (with or without `/merged`) the editor merges the three files
   itself, with a three-way merge in `koopagit-core`. It shows theirs (top left), mine (top
   right) and the merged result (bottom), row by row, scrolled together. The `/merged` file's
   content is not read; it is only where Save writes. A `/merged` file without markers can be
   resolved.
2. With only `/merged`, the editor works from that file's conflict markers, as today, in the
   same three-pane view.
3. The difference keys stop at every changed block. The conflict keys (F8, Shift+F8) stop at
   conflicts.
4. The merged pane can be edited: typing, Backspace, Delete, Enter, Tab, cut, copy, paste,
   with the caret and selection keys of the two-way diff pane, and undo / redo. The block
   commands act on the block under the caret, or on the rows of a line selection.
5. Save with unresolved conflicts asks upstream's question and can write the file with
   conflict markers.
6. Save writes each line's own bytes and terminator (#23's `textfile`). After a save without
   conflicts, the editor asks to mark the file resolved when git still lists it as conflicted.
7. The whitespace and ignore-case options exist in this view. Changing one reloads the view,
   after upstream's question when there are unsaved edits.

The three-way merge is a pure function in `koopagit-core` with unit tests.

The work has three phases, in this order. Each phase ships on its own and leaves the tree green:

- **Phase 1**: the merge and the merged document in `koopagit-core` (no window change).
- **Phase 2**: the three-pane window on that document: loading, navigation, block commands,
  carets and copy in all panes, save, mark resolved, options, the `/merged`-only fallback.
- **Phase 3**: editing the merged pane, and undo / redo.

## What is there today

Line numbers are from commit 59aedf8.

- `crates/koopagit-dialogs/src/viewers.rs:1300` `conflict_window` parses conflict markers with
  `koopagit_core::conflict::parse`. With `/merged` it reads the merged file's markers. Without
  `/merged` it runs `git merge-file -p --diff3` (`merge_files`, `viewers.rs:1217`) and parses
  the output. A merged file without markers shows "No conflict markers found in this file." and
  Save stays off.
- The top list (`crates/koopagit-ui/ui/viewers.slint:206`, `ConflictViewer`) shows only the
  common lines and the conflict blocks, with a header row per block. Changes that git merged
  cleanly are not shown as differences, so the difference keys walk conflicts only
  (`viewers.slint:165`).
- The merged pane is a read-only `TextEdit` with a text preview (`merged_preview`,
  `viewers.rs:1092`). Nothing can be typed. There is no undo anywhere in the viewers.
- Save is refused while a block is unresolved (`conflict_flags`, `viewers.rs:1170`), and the
  exit question explains that conflicts must be resolved first (`viewers.rs:1637`).
- After a save from a marker file, the notice bar always asks "Mark the file as resolved?"
  (`viewers.rs:1576`).
- The conflict editor has no whitespace or case options.
- `crates/koopagit-dialogs/src/diffcaret.rs` moves a caret and a selection over one side of a
  `FileDiff` (`SideView`). It has no insert or delete.
- `crates/koopagit-core/src/mergeargs.rs:197`: `/merged` alone gives `MergeMode::Open`, which
  shows the usage box.

## How TortoiseGitMerge does it

Read from `src/TortoiseMerge/MainFrm.cpp`, `DiffData.cpp`, `BaseView.cpp`, `BottomView.cpp` and
`src/Resources/TortoiseMergeENG.rc` upstream.

- **The merge.** `DiffData::Load` reads base, theirs and mine (never the merged file) and runs
  `svn_diff_file_diff3_2`. A change on one side is taken into the merged view. A change made the
  same way on both sides is taken once. A conflict puts one empty "conflicted" line per row into
  the merged view, and mine and theirs into the side views. The merged file is only the save
  target.
- **Views.** Left "Theirs", right "Mine", bottom "Merged". All three views have the same rows
  and scroll together. Base is not a pane. Right-clicking the left or right header offers "Show
  diff separately", a two-way diff of base against that side.
- **Options.** Ignore whitespace and ignore case apply to the three-way diff. Each option change
  first runs `CheckForSave(Options)`: with unsaved edits a task dialog asks "Do you want to
  reload the documents to reflect the settings changes?\nNote: you will lose all changes you've
  made!", with "Save", "Don't save" and "Cancel" ("Stay with current settings"). Then
  `LoadViews` rebuilds everything from the three files.
- **Keys.** Next difference: F7, F11, Ctrl+Down, Alt+Down. Previous difference: Shift+F7,
  Shift+F11, Ctrl+F11, Ctrl+Up, Alt+Up. Next conflict: F8. Previous conflict: Shift+F8. Undo:
  Ctrl+Z and Alt+Backspace. Redo: Ctrl+Y.
- **Editing.** Typing on a conflicted line makes it an edited line. A conflict is resolved line
  by line by editing it, or at once by a block command. Every block command is one undo step.
- **Save with conflicts.** `HasConflictsWontKeep` shows "Unresolved conflicts!" with the text
  `IDS_ERR_MAINFRAME_FILEHASCONFLICTS` ("There are still unresolved conflicts in line %d! ..."),
  and two buttons: "Save" ("Save the file with the conflict markers.") and "Cancel" ("Resolve
  the conflicts first.", the default). Cancel moves to that line. Save writes each run of
  conflicted lines as `<<<<<<< .mine`, the mine lines of those rows, `=======`, the theirs lines,
  `>>>>>>> .theirs`, each marker line with mine's line ending.
- **Mark as resolved.** After a save that leaves no conflict, when the file is in a repository
  and the index still has conflict stages for it, it asks "Do you want to mark the file\n<path>\n
  as resolved?" with "Mark as resolved" and "Leave as conflicted". "Mark as resolved" runs
  `/command:resolve /closeonend:1 /noquestion /skipcheck /silent`.

## Phase 1: the merge and the document (`koopagit-core`)

### The three-way merge (new module `merge3.rs`)

```rust
pub enum ChunkKind { Unchanged, Mine, Theirs, Both, Conflict }
pub struct Chunk {
    pub kind: ChunkKind,
    pub base: Range<usize>, pub mine: Range<usize>, pub theirs: Range<usize>,
}
pub fn merge3(base: &[&str], mine: &[&str], theirs: &[&str], opts: &DiffOptions) -> Vec<Chunk>;
```

- It diffs base against mine and base against theirs with `diff::diff_lines` (the histogram
  diff the two-way view uses, with the same `DiffOptions`).
- The changed regions of both diffs are merged on base. Regions that overlap or touch (no
  unchanged base line between them) form one chunk, as git's and svn's diff3 do. Two insertions
  at the same base line form one chunk.
- A chunk changed only by mine is `Mine`, only by theirs is `Theirs`. A chunk changed by both is
  `Both` when the mine and theirs lines are the same text (compared exactly, whatever the
  options), else `Conflict`. Everything else is `Unchanged`.
- The chunks cover all three files in order, with no gaps.
- The inputs are the lines' decoded texts, without terminators. A last line without a
  terminator compares as different from the same text with one, so a change of only the final
  newline is a change of that line. A CRLF line and an LF line with the same text are equal.

### The merged document (new module `mergedoc.rs`)

`MergeDoc` holds the three inputs as `TextFile`s (base, mine, theirs), the chunks, and for each
chunk its merged lines:

```rust
pub enum MLine { Text { line: Line, edited: bool }, Conflicted }
```

- **Initial merged lines.** `Unchanged`, `Mine` and `Both` chunks take mine's lines. `Theirs`
  takes theirs' lines. `Conflict` takes `max(mine, theirs)` `Conflicted` lines.
- **The file's form.** The merged document takes mine's BOM, encoding, usual line ending and
  read-only state (UTF-16, UTF-32, NUL). Lines keep their bytes and terminator. A line from
  theirs takes mine's usual terminator (mine's, else theirs', else LF), as `DiffDoc` does for
  copied lines. The rule of `conflict::terminated` keeps a terminator on every line but the
  last.
- **Rows.** Each chunk has `max(theirs lines, mine lines, merged lines)` rows. In each pane a
  chunk's lines start at the chunk's first row, and the rest of the chunk's rows are padding
  in that pane. A row is `(theirs: Option<usize>, mine: Option<usize>, merged: Option<usize>,
  chunk)`. The rows are computed from per-chunk counts with a prefix sum, so a row's chunk is a
  binary search and an edit updates the sums from its chunk on.
- **Block state.** A chunk is unresolved while it holds a `Conflicted` line. A difference is any
  chunk that is not `Unchanged`. A conflict is a chunk of kind `Conflict`.
- **Block commands** replace merged lines and are one undo step each:
  - On a whole chunk: use theirs (theirs' lines), use mine, mine before theirs, theirs before
    mine.
  - On a row range (a line selection): for each chunk the range touches, the merged lines on
    the selected rows of that chunk are replaced by the chosen side's lines on the same rows
    (both sides' lines, in the chosen order, for the "before" commands). Rows where the side has
    padding give no line.
  - Use theirs' whole file and use mine's whole file: every chunk at once, one undo step.
- **Edits** (used in Phase 3, built and tested here). Positions are `(merged line, char)`.
  `replace(from, to, text)` deletes the text between two positions and inserts `text` (which
  may hold line breaks). It is one undo step.
  - An edited line is a UTF-8 line made from its new text, marked `edited`, and keeps its
    terminator. A new line is made the same way and gets the merged usual terminator.
    Untouched lines keep their bytes.
  - A `Conflicted` line acts as an empty line. An edit that types on it turns it into a text
    line. An edit that deletes it removes it. A line break inserted on it splits it into text
    lines.
  - New lines belong to the chunk of the line they were typed on. A deletion across chunks
    keeps the joined line in the first chunk and removes the deleted lines from the others.
- **Undo and redo.** Each step records, per chunk it touched, the merged lines before and after,
  and the caret before and after. `undo` and `redo` return the caret to restore. A new step
  clears the redo steps. Every typed character, every Backspace or Delete, every paste or cut
  and every block command is one step, as upstream saves one step per action.
- **Modified.** The document counts the step it is at and the step it was last saved at. It is
  modified when they differ, so undoing back to the saved step clears it.
- **Rendering.** `to_bytes(markers: bool)` writes the merged lines in order through
  `TextFile`'s save rules, so an edited line that the file's encoding cannot hold gives
  `SaveError::Unencodable` with its 1-based line number. With conflicted lines left, it writes
  each run of them as upstream: `<<<<<<< .mine`, the mine lines on those rows, `=======`, the
  theirs lines on those rows, `>>>>>>> .theirs`, each marker line with the usual terminator.
  `first_conflict()` gives the merged line number (1-based) of the first conflicted line.
- **From markers.** `MergeDoc::from_markers(&ConflictFile)` builds the same document from a
  marker file: common lines are `Unchanged` chunks, each block a `Conflict` chunk with its mine
  and theirs lines, and its base section as base when the file has diff3 markers. The mine and
  theirs "files" are the common lines plus that side's sections. The document takes the marker
  file's BOM, encoding and line ending.

`conflict::parse` and `conflict::Segment` stay. `conflict::Choice`, `chosen` and `render` go
once Phase 2 no longer uses them. `viewers::merge_files` (the `git merge-file` call) and its
tests go in Phase 2.

## Phase 2: the three-pane window

### Loading

- `viewers::ConflictArgs` keeps its titles, cleanup list and switches. `ConflictSource` becomes:

  ```rust
  pub enum ConflictSource {
      /// `/base /mine /theirs`; Save writes `target` (`/merged`, else mine).
      Files { base: PathBuf, mine: PathBuf, theirs: PathBuf, target: PathBuf },
      /// `/merged` alone: its conflict markers; it is also the save target.
      Markers(PathBuf),
  }
  ```

- `mergeargs::MergeMode` gains `Markers`: `/merged` with no base, mine, theirs or patch switch.
  It comes after `ThreeWay` and `TwoWay` and before `Open`. `merge_app` runs the conflict editor
  on it.
- The window shows at once and loads on a worker, as the two-way view does. Each input file
  goes through `mergeview::check_file`: a binary or too-big file stops with the two-way view's
  message for it, and a large one asks "Load it anyway?" in the notice bar
  (`large_file_question`, naming the file). A missing file loads as empty, as a missing stage
  does today.
- The worker reads the files as bytes, builds the `MergeDoc` with the current options, and
  sends it back. Writable rules stay as #93 settled them (`/readonly`, `/blame`, a read-only
  target, a target that cannot be encoded).

### The window (`MergeViewer` in `viewers.slint`, replacing `ConflictViewer`)

- **Layout.** The button row, then the theirs and mine panes side by side with their titles,
  then the merged pane with its title, then the notice bar and the status line with Save and
  Close. The three panes are lists over the same rows, bound to one scroll position, so they
  scroll together. A draggable divider (the shared splitter of `splitter.slint`) sits between
  the top panes and the merged pane. Its position is not saved.
- **Rows.** Each cell shows its pane's line number and text. A padding cell is drawn with the
  diff pane's padding stripes. There are no block header rows. Text is drawn like the diff
  pane's text: the same font settings, tab stops, long-line column window and horizontal
  scroll. There is no syntax colouring and no changed-character highlight.
- **Colours** (theme colours of the diff pane):
  - `Unchanged`: no colour.
  - `Mine` or `Theirs`: the changing side's cells and the merged cells in the added colour.
  - `Both`: all three panes in the added colour.
  - `Conflict`, unresolved: theirs in the removed colour, mine in the added colour, and the
    merged `Conflicted` lines in a new theme colour `diff-conflict-line` (a red tint, with Dark,
    Light and Classic values).
  - `Conflict`, resolved: today's resolved colour in all three panes.
  - Edited merged lines: a new theme colour `diff-edited-line` (a yellow tint, as upstream's
    edited lines).
  - The current block keeps today's outline.
- **Button row.** "Previous Difference", "Next Difference", "Previous Conflict", "Next
  Conflict", today's four "Use ..." buttons (on the current block), a "Whitespace" combo box
  ("Compare whitespaces", "Ignore whitespace changes", "Ignore all whitespaces") and an "Ignore
  case" checkbox. The options are hidden for a marker file, since nothing is diffed.
- **Status line.** "`<n>` conflict(s), `<open>` unresolved" and today's read-only note.
  "No conflict markers found in this file." stays only for a marker file without blocks.
- **Titles.** As today: left the theirs title, right the mine title, bottom the merged title.
- **Header menu.** Right-clicking the theirs or mine title shows "Show diff separately". It
  writes base's and that side's bytes into new temp files (`tempfiles::new_file`) and starts
  `koopagit-merge /base:<base copy> /mine:<side copy> /basename:Base /minename:<side title>
  /readonly /deletebasetheirsmineonclose`, so base is seen against either side. For a marker
  file without a base section the entry is disabled.

### Carets, selection and copy

- `diffcaret` is generalized: the moves, `select_word`, `select_all`, `clamp`, `drawn`,
  `pos_at` and `selection_text` take a trait for "the line at list row `i`" instead of
  `SideView`. `SideView` implements it, so the two-way pane does not change. Each merge pane
  implements it over its cells, and padding rows are skipped as today.
- Each of the three panes has a caret and a selection, with the two-way pane's keys and mouse
  (arrows, Home, End, PgUp, PgDn, Ctrl+Home, Ctrl+End, word moves, Shift to extend, click,
  drag, double-click a word, Ctrl+A, Ctrl+C and Ctrl+Insert). F6 and Ctrl+Tab move focus between
  the panes. The merged pane has focus when the window opens. A `Conflicted` line holds the caret
  as an empty line.
- The block under the caret is the chunk of the focused pane's caret row. It is the current
  block (outlined). Moving the caret into another changed block makes that block current.

### Navigation

- Next / Previous Difference (F7, F11, Ctrl+Down, Alt+Down; Shift+F7, Shift+F11, Ctrl+F11,
  Ctrl+Up, Alt+Up) move to the next or previous chunk that is not `Unchanged`.
- Next / Previous Conflict (F8, Shift+F8) move to the next or previous `Conflict` chunk that is
  still unresolved.
- Moving puts the merged pane's caret on the block's first row and scrolls it two rows from the
  top, as today. When the window opens, it moves to the first unresolved conflict, else the
  first difference.

### Block commands

- The menus of `vmenu::three_pane` and the keys of today (Ctrl+F9, Shift+F12 / Ctrl+F10,
  Ctrl+Shift+F9, Ctrl+Shift+F10) act on the focused pane's line selection when it spans rows,
  else on the block under the caret. "Use this whole file" acts on every chunk.
- "Copy" in a pane's menu copies the selection, else the block's lines of that pane.
- After a block command on a whole block, the caret moves to the next unresolved conflict, as
  today.
- With `/readonly` or `/blame`, the block commands still change the view, as #93 settled, and
  nothing can be saved.

### Save

- Save (button, Ctrl+S, the exit question's "Save") with no conflicted line left writes
  `to_bytes(false)` to the target.
- With conflicted lines left, the notice bar shows upstream's question as an error:
  `IDS_ERR_MAINFRAME_FILEHASCONFLICTS` with the line number of `first_conflict()` (the full
  upstream English string, copied from `TortoiseMergeENG.rc`), and the buttons "Save" and
  "Cancel". "Save" writes `to_bytes(true)`. "Cancel" moves the merged caret to that line and
  saves nothing. When the question came from the exit question, "Save" closes the window after
  writing, and "Cancel" keeps it open.
- An encoding error shows "Saving failed: line `<n>` cannot be written in `<encoding>`" and
  writes nothing, as the two-way view.
- `can-save` is on when the target is writable and the document is modified (or a save is
  required, as #93 settled). For `Files` without `/merged`, the window also counts as modified
  while the rendered result differs from the mine file's bytes, as #93 settled.

### Mark as resolved

After a save that wrote no conflict markers, the editor runs `git ls-files -u -z -- <target>`
in the target's folder. When git lists stages for it, the notice bar asks "Do you want to mark
the file\n`<target path>`\nas resolved?" with "Mark as resolved" and "Leave as conflicted".
"Mark as resolved" starts `/command:resolve /path:<target> /closeonend:1 /noquestion /skipcheck
/silent` and closes the window, as today. "Leave as conflicted" keeps it open, or closes it when
the save came from the exit question. A git error or an empty answer asks nothing. This replaces
today's question after every marker-file save, and also applies to `/base /mine /theirs
/merged`.

### Options

- The options start at "Compare whitespaces" and case-sensitive each time, as the two-way view
  (it does not save them either).
- Changing an option without unsaved edits reloads at once: the worker re-reads the three files
  and rebuilds the document with the new options. The caret goes to the first unresolved
  conflict.
- With unsaved edits, the notice bar asks "Do you want to reload the documents to reflect the
  settings changes?\nNote: you will lose all changes you've made!" with "Save", "Don't save" and
  "Cancel". "Save" saves (through the conflict question when needed) and then reloads. "Don't
  save" reloads. "Cancel" sets the option back.

### Exit code

1 when a conflicted line is left as the window closes, else 0 (`conflict_exit_code` reads the
document).

## Phase 3: editing the merged pane

- `diffcaret` gains the editing keys, as a pure mapping from a key to an edit on the document
  and the new caret:
  - Typed text: a key event's text that is printable, without Ctrl, or with Ctrl and Alt
    together (AltGr). It replaces the selection, else it is inserted at the caret.
  - Backspace and Delete: the selection, else the char before or after the caret, joining lines
    at a line's start or end.
  - Enter: a line break. Tab: a tab character.
  - Ctrl+X and Shift+Delete: cut. Ctrl+V and Shift+Insert: paste (`clipboard::text()`; CRLF and
    LF in the text both break lines).
  - Ctrl+Z and Alt+Backspace: undo. Ctrl+Y: redo.
- Each key calls `MergeDoc::replace`, `undo` or `redo`, updates the rows that changed, and
  places the caret. The caret's display column is kept, as for Up and Down.
- The theirs and mine panes cannot be edited. In them, editing keys do nothing.
- A read-only view (`/readonly`, `/blame`, a target that cannot be written back) takes no
  edits, but undo and redo of block commands still work.
- The merged pane's menu gains "Undo" and "Redo" at its top, greyed when there is nothing to
  undo or redo, then "Cut", "Copy" and "Paste", then the block entries.

## `docs/divergences.md`

In "Diff, merge and blame viewers":

- **"Conflict editor"**: now the three-pane view of TortoiseGitMerge. Remaining differences: no
  syntax colouring or changed-character highlight in it, and the merged pane does not list the
  base lines a block removes ("Show diff separately" shows them). With only `/merged`, the view
  is built from the file's markers, which upstream does not do (it shows the Open dialog).
- **"Three-way view without `/merged`"**: the merge is KoopaGit's own diff3, not `git
  merge-file`. A save writes into mine, and the mark-resolved question follows upstream's rule.
- **"Conflict editor difference keys"**: removed. The keys now match upstream.
- **"Viewer exit"**: the three-way view can save with conflicts, keeping markers, after the
  question. The row keeps only the notice bar instead of a task dialog.
- **"TortoiseGitMerge menus"**: in the three-way view the block commands act on a line
  selection or on the block under the caret, and the theirs and mine titles have the "Show diff
  separately" menu. The two-way view keeps its row as it is.
- **"KoopaGitMerge / KoopaGitUDiff / KoopaGitBlame"**: undo and redo, text editing, the
  selection and clipboard keys and F6 / Ctrl+Tab now exist in the three-way view.
- **"Viewer arrow/Home/End keys"**: the conflict editor moves a caret in the focused pane.
- **"Syntax colouring"**: unchanged ("Not applied to the conflict editor").

`docs/spec/spec-merge.md` gets a "Three-way view" section with the upstream behaviour above.

## Tests

- `merge3`: a clean merge (one side changes one line, the other side another); a conflict; the
  same change on both sides (`Both`); one side deletes a block the other leaves; one side
  deletes a block the other changes (`Conflict`); two insertions at the same place; changes on
  adjacent lines (one chunk, `Conflict`); a CRLF mine against LF base and theirs (no
  difference from the endings alone); a mine without a final newline; a change of only the
  final newline; empty base (add/add); whitespace and ignore-case options turning a change into
  `Unchanged`.
- `mergedoc`: initial merged lines per chunk kind; rows and padding per chunk; row to chunk;
  each block command on a whole chunk and on a row range across two chunks; whole-file
  commands; `replace` typing on a conflicted line, deleting conflicted lines, a line break in
  the middle of a line, a deletion across chunks; undo and redo of each, the redo list cleared
  by a new step, modified after undo back to the saved step; `to_bytes` keeps untouched bytes
  in a Windows-1252 CRLF file, gives `Unencodable` for an edited line, writes markers with
  `.mine` / `.theirs` labels for each run of conflicted lines and mine's terminator;
  `first_conflict`; `from_markers` with and without diff3 sections.
- `mergeargs`: `/merged` alone gives `Markers`; with a base, mine and theirs it stays
  `ThreeWay`.
- `diffcaret`: the existing tests run on the trait; the editing key mapping (typed text, AltGr,
  Ctrl+letter ignored, Backspace and Delete at line edges, Enter, Tab, paste with CRLF, undo
  keys).
- Window logic as pure functions: the save decision (writable, modified, conflicts) gives
  write, ask or refuse; the mark-resolved decision from `git ls-files -u` output (with a real
  git: a conflicted file gives the question, a resolved one does not); the option-change
  decision (reload, or ask); next and previous difference and conflict over a chunk list; the
  cell colour of each chunk kind and line state.

## Out of scope

- A base pane, and upstream's other three-way views (no one-pane or "theirs and base" layout).
- Find, Go to line, Save as and Reload in the three-way view (their divergence row stays).
- Syntax colouring and the changed-character highlight in the three-way view.
- Saving the options, and the comment and regex filter options.
- Editing in the two-way view.

## To-dos

None.

## Decisions

### Decision 1: How is the three-way view computed, now that #93 chose `git merge-file`?

- **A three-way merge in `koopagit-core`, for every source with three files.** The chunks
  give the aligned rows of three panes, and the whitespace and case options apply.
- **Keep `git merge-file -p --diff3` and parse its markers.** No new merge code, but the output
  has only the conflicts, so the panes cannot show the changes git merged on its own, and the
  options cannot apply.

**Recommended:** a three-way merge in `koopagit-core`.
**Chosen:** a three-way merge in `koopagit-core`.
**Why:** the issue asks for it, and its goals (every difference shown and navigable, aligned
panes, options) need the structured chunks that marker text does not give. This replaces #93's
Decision 1, which listed this option as the larger alternative.

### Decision 2: A maintained diff3 crate, or diff3 on the existing line diff?

- **diff3 on `diff::diff_lines`.** It reuses gix's histogram diff and the `DiffOptions`
  normalisation the two-way view already has, and gives chunks with line ranges.
- **A crate such as `diffy`.** Its merge returns merged text with markers, uses its own diff
  and has no whitespace or case options.
- **`gix-merge`'s text merge.** Maintained and already near the dependency tree, but it also
  writes merged bytes, not chunks.

**Recommended:** diff3 on `diff::diff_lines`.
**Chosen:** diff3 on `diff::diff_lines`.
**Why:** the view needs chunk ranges and the options; the crates found give only merged text,
and the merge step on top of two existing diffs is short and fully unit-tested.

### Decision 3: How are the merged pane's rows aligned with theirs and mine?

- **One row list for all three panes, per chunk the longest of the three, padding the
  others.** The panes scroll together, as upstream's views do, and a row's block is known in
  every pane.
- **The merged pane as its own list, synced by block.** Simpler edits, but the panes drift
  apart inside a block and a selection's rows mean different things per pane.

**Recommended:** one row list for all three panes.
**Chosen:** one row list for all three panes.
**Why:** upstream keeps the three views on the same rows, and the block commands on a line
selection need the same rows in every pane.

### Decision 4: Where is BASE available?

- **"Show diff separately" on the theirs and mine titles, as upstream.** A read-only two-way
  window of base against that side.
- **A fourth pane with base.** Upstream has no base pane in this view.
- **The removed base lines as rows in the merged pane, as upstream draws them.** Closer to
  upstream's look, but those rows are not part of the file, and the caret, edits and save
  would have to skip them.

**Recommended:** "Show diff separately".
**Chosen:** "Show diff separately".
**Why:** it is upstream's own way to see base, and it keeps the merged pane's rows equal to
the file's lines. The removed rows are a recorded divergence.

### Decision 5: What does `/merged` alone do?

- **The marker-based view, in the same window.** The issue asks for the marker path as the
  fallback, and a marker file gives the same document through `from_markers`.
- **The Open dialog, as upstream.** The dialog is not built yet (#93 Phase 3), and its fields
  would be empty.

**Recommended:** the marker-based view.
**Chosen:** the marker-based view.
**Why:** the issue keeps this path, and it is the only way to resolve a file with markers when
the three stages are not at hand. It is recorded as a divergence.

### Decision 6: Is each typed character its own undo step?

- **Yes, as upstream.** `BaseView` saves one undo step per action.
- **Group a run of typing into one step.** Common in other editors, but not upstream.

**Recommended:** one step per action, as upstream.
**Chosen:** one step per action, as upstream.
**Why:** parity is the rule, and the step model stays simple.

### Decision 7: When is "Mark as resolved" asked after a save?

- **Upstream's rule: no conflict left, and git still lists stages for the file.** For every
  source.
- **Today's rule: after every save of a marker file.**

**Recommended:** upstream's rule.
**Chosen:** upstream's rule.
**Why:** the issue asks for upstream's behaviour, and asking after a save that kept markers, or
for a file that is not conflicted, offers a wrong action.

### Decision 8: How is the merged pane built?

- **A new three-pane component with its own rows, reusing the diff pane's text drawing and a
  generalized `diffcaret`.** The `DiffPane` global, used by the Log and Compare Revisions,
  stays two-sided.
- **Extend the `DiffPane` global to three sides.** One component, but every user of the pane
  would carry the third side and the editing.
- **A Slint `TextEdit`.** It has no insert API and cannot align rows (the "Commit message
  editor" divergence).

**Recommended:** a new three-pane component with a generalized `diffcaret`.
**Chosen:** a new three-pane component with a generalized `diffcaret`.
**Why:** the issue names the hand-built pane and `diffcaret.rs` as the base for editing, and
keeping it out of the shared `DiffPane` leaves the Log and Compare Revisions untouched.

### Decision 9: Which merge result counts as `Both` under the ignore options?

- **Only an exact match of the mine and theirs lines.** A change that differs only in
  whitespace or case on the two sides stays a conflict.
- **A match after the options' normalisation.** Fewer conflicts, but mine's text would win
  silently over a different theirs.

**Recommended:** only an exact match.
**Chosen:** only an exact match.
**Why:** upstream also keeps such lines conflicted ("Conflicted_Ignored"), and a silent choice
between two different texts would lose a change.

### Decision 10: How is the work split?

- **One item in three phases** (core, window, editing), each green on its own.
- **Three issues.** The window and the editing both need the document of Phase 1 first.

**Recommended:** one item in three phases.
**Chosen:** one item in three phases.
**Why:** the phases follow one data model, and each one leaves a working conflict editor.
