# KoopaGitMerge: size and binary guard, loading and diffing off the UI thread, no re-diff on right-click

Issue: #33

## Goal

KoopaGitMerge copes with large and binary files, and stays responsive while it works:

1. Before a file is loaded, KoopaGitMerge checks it. A binary file is not loaded: the window says
   that it is not a valid text file. A file over 20 MB is loaded only after the user confirms. A
   file of 2 GiB or more is refused.
2. Reading the files and computing the diff run on a worker thread. The window shows at once,
   and a block command or a change of the diff options no longer blocks the window while the
   diff is computed again.
3. The syntax colouring shares the diff's lines instead of copying both sides.
4. Right-clicking a row finds its block in the diff that is already shown. It no longer runs a
   whole diff of the document up to 16 times before the menu opens. "Copy", "Mark this block" and
   "Unmark this block" do not compute the diff again.
5. In the conflict editor, "Use whole file" sets every block and refreshes once. Moving to a
   conflict no longer rebuilds every row.

## What is wrong today

Line numbers are from commit 4471707, after #23.

- `crates/koopagit-dialogs/src/viewers.rs:65` `read_file` reads any file whole, of any size, and
  binary files load as text (read-only since #23, because they hold NUL bytes). The built-in diff
  pane shows "Binary files differ" or "too large" placeholders that send the user to
  KoopaGitMerge with Enter (`crates/koopagit-core/src/diffload.rs:13-14`), so KoopaGitMerge is
  exactly where these files end up.
- `viewers.rs:236` loads both files and `viewers.rs:302` computes the first diff before the window
  shows. `recompute` (`viewers.rs:266`) runs `lines_diff` on the UI thread after every block
  command, every mark, every "Copy" and every change of the whitespace or case options.
- `HighlightJob::of` (`crates/koopagit-dialogs/src/diffpane.rs:211`) clones both sides' display
  lines for the colouring worker.
- `dynmenu.slint` calls `root.blocks()` 16 times when a menu opens. Each call reaches
  `on_pane_menu` (`viewers.rs:336`), which calls `hunk_at_row` before it asks the menu cache.
  `hunk_at_row` calls `DiffDoc::hunk_at` (`crates/koopagit-core/src/mergeview.rs:98`), which runs
  `diff_lines` over the whole document.
- In the conflict editor, "Use their whole file" and "Use my whole file" (`viewers.rs:846`) call
  `choose` once per block. Each call rebuilds every row and the merged preview, and moves to the
  next block. `header_row` (`viewers.rs:724`) rebuilds every row to find one header.

The issue also names `left_raw` / `right_raw`. #23 removed them: the document now holds each
line's bytes, which the byte-preserving save needs, and no other copy of the raw text.

## How TortoiseGitMerge does it

Read from `src/TortoiseMerge/FileTextLines.cpp`, `DiffData.cpp`, `MainFrm.cpp` and
`src/Resources/TortoiseMergeENG.rc` upstream:

- `CFileTextLines::CheckUnicodeType` reads the whole file and calls it binary when any aligned
  4-byte word is zero. `Load` then fails with `IDS_ERR_FILE_BINARY`:
  "The file\n%s\nis not a valid text file!".
- A file of `INT_MAX` bytes (2 GiB) or more fails with `IDS_ERR_FILE_TOOBIG`: "The file is too
  big". Smaller files load without a question, whatever their size.
- `CMainFrame::LoadViews` shows the error in a message box and leaves the window open with empty
  views.
- Loading and the diff run on the UI thread.

KoopaGit keeps the messages and the 2 GiB limit, and differs where Decisions 1, 2 and 3 say. The
differences are recorded in `docs/divergences.md`.

## Design

### Checking a file before loading it (`koopagit-core`)

`mergeview.rs` gets the check, with no GUI dependency:

- `pub const LARGE_FILE_BYTES: u64 = 20 * 1024 * 1024;` (20 MB) and
  `pub const MAX_FILE_BYTES: u64 = i32::MAX as u64;` (2 GiB, as upstream).
- `pub enum FileCheck { Text, Binary, Large, TooBig }` and
  `pub fn check_file(len: u64, head: &[u8]) -> FileCheck`. `len` is the file's size and `head`
  is up to its first 8000 bytes. The rules, in this order:
  - `len >= MAX_FILE_BYTES`: `TooBig`.
  - `head` starts with a UTF-16 or UTF-32 byte order mark (`FF FE`, `FE FF`, `00 00 FE FF`):
    not binary. Such a file loads read-only, as #23 settled.
  - `head` holds a NUL byte: `Binary`.
  - `len > LARGE_FILE_BYTES`: `Large`.
  - Otherwise `Text`.
- The NUL test is git's rule, which the built-in pane already uses (`compare::classify`). It moves
  into `pub fn is_binary(head: &[u8]) -> bool` in `compare.rs` (NUL in the first 8000 bytes), and
  both `compare::classify` and `check_file` call it. The built-in pane does not change.
- A file with a NUL byte after its first 8000 bytes is not binary. It loads read-only, as today.
- A missing or unreadable file counts as an empty text file, as today.

### Loading in the two-way window (`viewers::run_diff`)

`run_diff` builds and shows the window at once. A `LatestWorker` (the existing
`crate::worker::LatestWorker`, newest request wins) does the work. It takes two kinds of
requests:

- **Load**: both paths, the diff options and whether large files are allowed. The worker reads
  each file's size from its metadata and its first 8000 bytes, and calls `check_file`. Then:
  - Either side `TooBig`: the result is a refusal with the text "The file is too big".
  - Else either side `Binary`: a refusal with "The file <path> is not a valid text file!", with
    that side's path. The left side is named when both are binary.
  - Else either side `Large` and large files are not allowed: a question with the larger file's
    side and size.
  - Else the worker reads both files whole, loads them with `TextFile::load`, builds the
    `DiffDoc`, and computes the diff. The result is the document and the diff.
- **Diff**: the document's version number, the decoded text of both sides and the diff options.
  The result is the diff, with the version it was computed for.

While the first load runs, the panes are empty, the status line says "Loading...", Save is off
and the block menus have no block commands. A change of the diff options during that time starts
the load again with the new options.

When a result arrives on the UI thread:

- **A refusal**: the panes stay empty and show the text as their placeholder. The status line
  shows it too. Save stays off, the block menus have no block commands, and closing asks
  nothing. The window stays open, as upstream.
- **A question**: the notice bar says "The right file is 34.2 MB. Loading it can take a long time
  and use a lot of memory. Load it anyway?", with the side and the size in MB to one decimal
  (1 MB = 1,048,576 bytes). Its buttons are "Load" and "Close". "Load" sends the load again with
  large files allowed. "Close" closes the window. The notice bar already carries the exit
  question; the window keeps one value saying which question it shows, as the conflict editor
  does with `ConflictAsk`.
- **A loaded document**: the document is stored, the diff is shown, and the status line, the
  editable sides and the read-only note are set as today. The first-difference or `/line` jump
  happens now, once.
- **A diff**: shown only when its version equals the document's version. An older diff is
  dropped, because a newer request is already on its way.

### Computing the diff again after a change

- Every change of the document (a block command, "Use this whole file", "Leave only marked
  blocks") and every change of the whitespace or case options adds 1 to the version number,
  invalidates the menu cache and sends a Diff request with that number. A change of the document
  also sets Save, as today.
- The request owns a copy of both sides' decoded text, made on the UI thread. This copy lives
  only until the worker has finished. The worker moves the strings into the diff's raw lines
  (`raw_line` removes a `\r` in place), so the finished diff holds no extra copy.
  `lines_diff` takes the two sides as `Vec<String>` for this.
- **Until the diff for the current version is shown, block commands are off.** The menus show
  no block commands, and F12 does nothing. A block command uses the row numbers of the diff on
  screen, and those would point at the wrong lines while the diff is older than the document.
  The window knows this from the shown diff's version.
- "Mark this block" and "Unmark this block" change only the marks. They invalidate the menu cache
  and compute no diff. "Copy" changes nothing and computes no diff.

### Sharing the diff with the colouring worker

- The diff pane holds its diff as `Arc<FileDiff>` instead of `Rc<FileDiff>`
  (`DiffPaneModel::set`, `replace`, `current_diff` and the pane's own field). Callers in
  `viewers.rs`, `filediff.rs`, `log.rs` and the tests change `Rc::new` to `Arc::new`.
- `HighlightJob` holds the path and an `Arc<FileDiff>`, and colours `diff.left` and
  `diff.right` from it. It copies no lines. The built-in pane (Compare Revisions and the Log)
  sends its finished diff as an `Arc<FileDiff>` in place of `Box<FileDiff>`, so it gains the same.

### Finding a block from a row (`mergeview`)

- `pub fn hunks_of_rows(rows: &[AlignedRow]) -> Vec<Hunk>` groups each run of non-Equal rows into
  a hunk. Its left start is the smallest left line in the run, or, when the run has no left
  line, the line after the left line of the Equal row before it (0 at the top). Its left length
  is the number of rows in the run with a left line. The right side works the same way. This
  gives the same hunks as `hunks_of(diff_lines(..))` for the same text and options, because
  `align` turns each run of deletions and insertions between two equal lines into one run of
  non-Equal rows.
- `pub fn hunk_at_row(rows: &[AlignedRow], blocks: &[usize], hunks: &[Hunk], row: usize) ->
  Option<Hunk>`: `None` on an Equal row; otherwise the hunk whose block start (`FileDiff::blocks`)
  is the last one at or before `row`, found by binary search.
- The window computes `hunks_of_rows` once for each diff it shows and keeps it with that diff.
- `on_pane_menu` asks the menu cache first and finds the hunk only inside the cache's build
  closure. The 16 calls for one menu find the hunk at most once.
- `DiffDoc::hunk_at` is removed. `DiffDoc::leave_only_marked` takes the hunks of the shown diff
  instead of computing its own. `DiffDoc::hunks` stays for tests.

### Conflict editor (`viewers::run_conflict`)

- The rows of the conflict view do not depend on the choices: a block always has one header row
  and as many rows as its longer side. `conflict_header_rows(segments) -> Vec<usize>` gives each
  block's header row. It is computed once, when the file is loaded. `header_row` and `go` use it.
- Choosing one block replaces only that block's rows in the model (`set_row_data` for its header
  and line rows). The merged preview and the status line are built again, as today. The move to
  the next unresolved block does not change.
- "Use their whole file" and "Use my whole file" set every block's choice, then refresh once:
  the rows, the merged preview and the status line. They do not move to another block.
- Loading the conflict file stays on the UI thread. Parsing it is one pass over the file, with no
  diff.

### `docs/divergences.md`

The build adds a row to the "Diff, merge and blame viewers" table:

| Area | TortoiseGit | KoopaGit | Reason |
|---|---|---|---|
| KoopaGitMerge: binary and large files | A file is binary when any aligned 4-byte word in it is zero. It shows "The file … is not a valid text file!" in a message box. Files of 2 GiB or more are refused with "The file is too big". Other files load without a question, on the UI thread. | A file is binary when its first 8000 bytes hold a NUL byte, as in git and the built-in diff; UTF-16 and UTF-32 files with a byte order mark are not binary. The same messages show in the panes and the status line, not in a message box. Files over 20 MB load only after the user confirms in the notice bar. Loading and the diff run on a worker thread, and block commands wait until the diff is current. | The same binary rule as the built-in diff, which sends these files to KoopaGitMerge. KoopaGit holds several copies of each line for the slint view, so very large files need a warning before they use that memory. |

### Tests

In `koopagit-core` (unit tests next to the code):

1. **File check.** `check_file` returns: `Binary` for a NUL at byte 0 and at byte 7999; `Text`
   for a NUL only at byte 8000 or later; `Text` for a UTF-16LE file with a BOM, a UTF-16BE file
   with a BOM and a UTF-32 file with a BOM, all full of NUL bytes; `Text` for an empty file;
   `Large` for `len = LARGE_FILE_BYTES + 1`; `Text` for `len = LARGE_FILE_BYTES`; `TooBig` for
   `len = MAX_FILE_BYTES`, also when the head holds a NUL. No large file is written: the size is
   a number.
2. **`is_binary`.** The existing `compare.rs` tests still pass, and `is_binary` agrees with the
   rule above.
3. **Hunks from rows.** For a set of document pairs, `hunks_of_rows(align(diff_lines(a, b)))`
   equals `DiffDoc::hunks`: a change in the middle, lines added at the top, at the bottom and
   into an empty file, lines removed at the top and at the bottom, a block mixing changed, added
   and removed lines, and the same pairs under "ignore all whitespace" and "ignore case".
4. **The hunk lookup does not diff.** `hunk_at_row` takes only rows, block starts and hunks. It
   has no access to the text, so it cannot run a diff. The test checks it on every row of a diff:
   `None` on Equal rows, and on every other row the hunk that contains the row's left or right
   line.
5. **"Leave only marked blocks"** with hunks passed in gives the same bytes as the existing test.

In `koopagit-dialogs`:

6. **Load results.** The function the worker runs for a Load request, called directly with files
   in a temporary directory: a binary left file gives the refusal naming the left path; a missing
   file loads as empty; a file over the limit gives the question unless large files are allowed.
   The large case writes one file of `LARGE_FILE_BYTES + 1` bytes.
7. **Version check.** A diff whose version is older than the document's is not shown, and block
   commands are off until the current one is. This is tested on the small state struct that holds
   the document version, the shown diff's version and its hunks, without a window.
8. **Conflict header rows.** `conflict_header_rows` gives the indices of the `kind == 2` rows of
   `conflict_rows` for a file with three blocks of different sizes. Choosing all blocks at once
   gives the same rows and merged preview as choosing them one by one.
9. The existing tests in `viewers.rs`, `tests/keyboard_viewers.rs` and `tests/diffpane.rs` keep
   passing, adapted to `Arc<FileDiff>` and the new `lines_diff` signature.

## Out of scope

- Loading the conflict editor's file on a worker, and a size or binary check there. Git does not
  write conflict markers into binary files, and parsing has no diff.
- Showing the merged preview in something lighter than one `TextEdit`.
- Fewer copies of each line inside `TextFile` (decoded text and bytes) or in the slint rows.
- A cancel button for a load or diff that is running.
- Any change to the built-in diff pane's limits or placeholders.

## To-dos

None.

## Decisions

### Decision 1: Which rule decides that a file is binary?

- **A NUL byte in the first 8000 bytes, unless the file starts with a UTF-16 or UTF-32 byte order
  mark.** Git's rule, already used by the built-in diff pane.
- **Any aligned 4-byte word of zeros anywhere in the file,** as TortoiseGitMerge does.

**Recommended:** a NUL byte in the first 8000 bytes, with the byte order mark exception.
**Chosen:** a NUL byte in the first 8000 bytes, with the byte order mark exception.
**Why:** the issue asks for this rule, and the built-in pane, which sends binary files here,
already uses it. It needs only the file's head, so a binary file is never read whole. The byte
order mark exception keeps UTF-16 and UTF-32 files readable, as #23 settled. Upstream's rule
would call ASCII UTF-32 files binary.

### Decision 2: What happens to a large file?

- **Over 20 MB, ask in the notice bar; 2 GiB or more, refuse.**
- **Refuse over a limit,** like the built-in pane's 1 MB.
- **No question below 2 GiB,** as TortoiseGitMerge does.

**Recommended:** over 20 MB ask; 2 GiB or more refuse.
**Chosen:** over 20 MB ask; 2 GiB or more refuse.
**Why:** the built-in pane sends every file over 1 MB here, so KoopaGitMerge must open those.
Files up to 20 MB open without a question, and the worker keeps the window responsive. Above
that, each line is held several times (bytes, decoded text, display text, raw text and a slint
row), so a big file can use gigabytes. The user decides. The 2 GiB limit and its message match
upstream.

### Decision 3: Where does the binary or too-big message show?

- **In the panes' placeholder and the status line, with the window left open.**
- **In a message box, then an empty window,** as upstream.

**Recommended:** in the panes' placeholder and the status line.
**Chosen:** in the panes' placeholder and the status line.
**Why:** the built-in pane already shows such messages as a placeholder, and KoopaGitMerge
already reports save errors in its status line and notice bar. The text is upstream's.

### Decision 4: How do block commands stay correct while the diff is computed on the worker?

- **A version number on the document. Block commands are off until the shown diff is for the
  current version.**
- **Keep the diff on the UI thread after a block command, and use the worker only for loading.**
- **Let block commands run on the shown diff even when it is older.**

**Recommended:** a version number, with block commands off until the diff is current.
**Chosen:** a version number, with block commands off until the diff is current.
**Why:** the issue asks for the diff after each block edit and each option change to run on the
worker. A block command on an old diff would change the wrong lines, or group them as the old
options did. The wait is as long as one diff, which is what the
UI thread blocks for today.

### Decision 5: How does a right-click find its block?

- **From the shown diff's rows, with the hunks computed once per diff.**
- **Cache the hunks of `DiffDoc::hunks` per recompute.** Still one extra full diff per change.

**Recommended:** from the shown diff's rows.
**Chosen:** from the shown diff's rows.
**Why:** the rows already hold every hunk, so no second diff is needed, and the hunk always
matches what the user sees and clicked.

### Decision 6: How does the colouring worker get the lines without copying them?

- **The pane holds `Arc<FileDiff>`, and the colouring job holds the same `Arc`.**
- **Only the display lines in `FileDiff` become `Arc<[String]>`.**

**Recommended:** the pane holds `Arc<FileDiff>`.
**Chosen:** the pane holds `Arc<FileDiff>`.
**Why:** the change is one type in the pane's signatures, and every caller's `Rc::new` becomes
`Arc::new`. Changing the fields would touch every place that reads or builds `FileDiff::left`
and `right`, including the tests. The built-in pane gains the same saving.

### Decision 7: What does "Use whole file" in the conflict editor do to the view?

- **Set every choice, then refresh once, and stay on the current block.**
- **Keep calling `choose` per block,** which refreshes and moves once per block.

**Recommended:** set every choice, then refresh once.
**Chosen:** set every choice, then refresh once.
**Why:** this is what the issue asks for. After every block is chosen there is no unresolved
block to move to, so the per-block moves did nothing the user could see.
