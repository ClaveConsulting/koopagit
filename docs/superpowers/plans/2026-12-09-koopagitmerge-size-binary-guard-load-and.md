# KoopaGitMerge: size and binary guard, load and diff off the UI thread — task plan

**Goal:** KoopaGitMerge refuses binary and huge files, asks before loading large ones, loads and
diffs on a worker, finds a right-clicked block without a second diff, and refreshes the conflict
editor once per change.

**Spec:** `docs/superpowers/specs/2026-12-09-koopagitmerge-size-binary-guard-load-and-design.md`

## Drift

- `FileDiff::placeholder` is `Option<&'static str>`, but the binary refusal names a path. The
  two-way window sets the pane's placeholder text itself after it shows an empty diff, and the
  field keeps its type. No diff is shown after a refusal, so nothing overwrites it.
- The spec does not say what a change of the diff options does after a refusal or while the
  large-file question shows. Such a change sends the load again with the same "large files
  allowed" flag, which gives the same refusal or question.
- The spec says the window computes `hunks_of_rows` once per shown diff. The worker computes it
  beside the diff and sends both, so the UI thread does none of that work.
- "Copy" is a block command in the two-pane menu (it needs the clicked block). While the shown
  diff is older than the document it is hidden with the others.

## Global constraints

- `LARGE_FILE_BYTES = 20 * 1024 * 1024`; `MAX_FILE_BYTES = i32::MAX as u64`.
- Binary: NUL in the first 8000 bytes, unless the head starts with `FF FE`, `FE FF` or
  `00 00 FE FF`. Check order: TooBig, BOM, Binary, Large, Text.
- Messages, verbatim: "The file is too big"; "The file <path> is not a valid text file!" (left
  named when both are binary); "Loading..."; "The right file is 34.2 MB. Loading it can take a
  long time and use a lot of memory. Load it anyway?" with buttons "Load" and "Close"
  (1 MB = 1,048,576 bytes, one decimal, the larger file's side).
- A missing or unreadable file counts as an empty text file.
- Block commands are off until the shown diff's version equals the document's version.
- Mark, Unmark and Copy compute no diff. The menu cache is asked before any hunk lookup.
- The product name is "KoopaGitMerge" in user-facing text.
- Every change ends with `cargo fmt --check`, clippy with `-D warnings` and `cargo test` passing.

## File list

- `crates/koopagit-core/src/compare.rs`: `is_binary`, used by `classify`.
- `crates/koopagit-core/src/mergeview.rs`: file check, `hunks_of_rows`, `hunk_at_row`,
  `leave_only_marked` taking hunks; `hunk_at` removed.
- `crates/koopagit-dialogs/src/diffpane.rs`: the pane and `HighlightJob` hold `Arc<FileDiff>`.
- `crates/koopagit-dialogs/src/filediff.rs`, `crates/koopagit-dialogs/src/log.rs`: send
  `Arc<FileDiff>`.
- `crates/koopagit-dialogs/src/viewers.rs`: `lines_diff` on owned lines, the two-way window's
  worker, load function and version state, the conflict editor's row updates.
- `crates/koopagit-dialogs/tests/diffpane.rs`: `Rc::new` to `Arc::new`.
- `docs/divergences.md`: the new row.

## Tasks

### Task 1: the file check

Deliverable: `koopagit-core` can classify a file from its size and head as Text, Binary, Large or
TooBig. Spec sections: "Checking a file before loading it", Tests 1 and 2. Files: `compare.rs`,
`mergeview.rs`. Produces `compare::is_binary(head: &[u8]) -> bool`,
`mergeview::{LARGE_FILE_BYTES, MAX_FILE_BYTES}`, `mergeview::FileCheck { Text, Binary, Large,
TooBig }` and `mergeview::check_file(len: u64, head: &[u8]) -> FileCheck`.

### Task 2: the right-click block lookup

Deliverable: a right-click finds its block from the shown diff's rows, asks the menu cache first,
and Mark, Unmark and Copy compute no diff. Spec sections: "Finding a block from a row", the last
bullet of "Computing the diff again after a change", Tests 3, 4 and 5. Files: `mergeview.rs`,
`viewers.rs`. Produces `mergeview::hunks_of_rows(rows: &[AlignedRow]) -> Vec<Hunk>`,
`mergeview::hunk_at_row(rows, blocks, hunks, row) -> Option<Hunk>`, and
`DiffDoc::leave_only_marked(&mut self, hunks: &[Hunk])`. `DiffDoc::hunk_at` is removed. The
window keeps the shown diff's hunks beside it (still computed on the UI thread here; task 4 moves
them to the worker).

### Task 3: sharing the diff with the colouring worker

Deliverable: the diff pane holds `Arc<FileDiff>`, `HighlightJob` holds the same `Arc` and copies
no lines, and `lines_diff` takes `Vec<String>` sides and moves them into the raw lines. Spec
sections: "Sharing the diff with the colouring worker", the `lines_diff` bullet of "Computing the
diff again after a change", Test 9. Files: `diffpane.rs`, `filediff.rs`, `log.rs`, `viewers.rs`,
`tests/diffpane.rs`. Produces `DiffPaneModel::{set, replace, show_file}` taking `Arc<FileDiff>`,
`current_diff() -> Arc<FileDiff>`, `HighlightJob::of(path: &str, diff: Arc<FileDiff>)`, and
`lines_diff(left: Vec<String>, right: Vec<String>, opts: &DiffOptions) -> FileDiff`.

### Task 4: loading and diffing on a worker

Deliverable: the two-way window shows at once, loads and diffs on a `LatestWorker`, refuses binary
and too-big files in the panes and status line, asks in the notice bar before a large file, and
keeps block commands off until the shown diff is current. Spec sections: "Loading in the two-way
window", "Computing the diff again after a change", "`docs/divergences.md`", Tests 6 and 7. Files:
`viewers.rs`, `docs/divergences.md`. Produces, inside `viewers.rs`: a `load_two_way(left, right,
opts, allow_large) -> LoadResult` function (`Refused(String)`, `Ask { right: bool, len: u64 }`,
`Loaded { doc, diff, hunks }`), the notice text function for the question, and a `DiffState`
struct (document version, shown version, hunks) with methods to start a change, accept a diff
for a version, and say whether block commands are on.

### Task 5: the conflict editor's refresh

Deliverable: the conflict editor computes each block's header row once, replaces only a chosen
block's rows, and "Use whole file" sets every choice and refreshes once without moving. Spec
section: "Conflict editor", Test 8. File: `viewers.rs`. Produces
`conflict_header_rows(segments: &[Segment]) -> Vec<usize>` and a function that writes one
block's rows into the row model at its header row.

## Spec coverage

- Checking a file: task 1. Loading in the two-way window: task 4. Computing the diff again: tasks
  2 (no diff on Mark/Unmark/Copy), 3 (`lines_diff` signature) and 4 (versions, worker).
- Sharing the diff with the colouring worker: task 3. Finding a block from a row: task 2.
- Conflict editor: task 5. `docs/divergences.md`: task 4. Tests 1-2: task 1; 3-5: task 2;
  6-7: task 4; 8: task 5; 9: task 3 and every task after it.
- To-dos: none, as the spec says.
