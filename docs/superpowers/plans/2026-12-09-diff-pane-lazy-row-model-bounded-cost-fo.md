# Task plan: diff pane lazy row model, bounded cost for very long lines, bucketed ruler marks

**Goal:** the shared diff pane does work in proportion to what is visible, not to the file's size,
while scrolling, folds, colouring, caret, selection, Copy and the ruler behave as before.

**Spec:** `docs/superpowers/specs/2026-12-09-diff-pane-lazy-row-model-bounded-cost-fo-design.md`

## Drift

- The spec names two callers of `set_highlight` (`log.rs`, `viewers.rs`). There is a third:
  Compare Revisions in `crates/koopagit-dialogs/src/filediff.rs`. It also owns its `Highlight`
  (the worker's `Loaded::Highlight` message) and moves it in the same way.
- The spec indexes lines whose raw text is over 4096 bytes. A raw line of tabs can be under 4096
  bytes while its display line is over 4096 characters, and so is windowed with no index. The
  build also indexes a line when its display text is over 4096 bytes. Every windowed line then
  has an index, and a line with no index is still at most 4096 raw bytes and 16384 display bytes.
- The ruler's buckets: for a file of fewer than 400 rows some buckets hold no row at all. Only a
  bucket that holds rows, none of which differ, ends a run. An empty bucket ends nothing, so a
  small file gets exactly today's marks, as the spec requires.

## Global constraints

- `LONG_LINE_COLS = 4096`: a display line with more characters is long and windowed.
- `WINDOW_CHUNK = 512`: the window is `[start, end)`, `start` = first visible column rounded
  down to 512, minus 512, at least 0; `end` = last visible column rounded up to 512, plus 512.
  Visible width counts as one chunk while `text_width` is 0.
- `CHECKPOINT = 256` characters between checkpoints of a `LineCols`.
- `MARK_BUCKETS = 400`: at most 400 ruler marks; a file of up to 400 rows gets today's marks.
- Tabs expand to 4-column stops (`diff::TAB_WIDTH`), as `display_col` counts them.
- `set_highlight(&self, hl: Highlight)` takes the colouring by value. Colouring of another
  diff (length mismatch) is dropped.
- Notifications: new diff and whole-file toggle reset; a fold opened at list row `i` hiding
  `count` rows sends row `i` changed, then `count - 1` rows added at `i + 1`; colouring sends
  one row changed per list row that is not a fold bar; a window move sends one row changed per
  shown long row.
- No `RefCell` borrow of the row model is held across a notification or a property set.
- `koopagit-core` stays free of GUI and OS dependencies.
- Behaviour of 89e7adf, ceec95d, ba95de7 and f0f3cd3 (caret and selection fixes) is kept; the
  existing tests change only by the one by-value `set_highlight` call.

## File list

- `crates/koopagit-core/src/linecols.rs` (new): `LineCols` index of one long line and `Line`,
  the one way to ask a line for its length, byte offsets and columns.
- `crates/koopagit-core/src/lib.rs`: registers `linecols`.
- `crates/koopagit-core/src/diffload.rs`: `LongLines` on `FileDiff`, filled by `file_diff`;
  `FileDiff::raw_line_at` and `shown_line_at`; bucketed `ruler_marks`.
- `crates/koopagit-dialogs/src/viewers.rs`: `lines_diff` fills `long_lines`; by-value colouring.
- `crates/koopagit-dialogs/src/diffcaret.rs`: caret moves, drawing, word selection and copy
  through `Line`, never collecting or walking a whole long line.
- `crates/koopagit-dialogs/src/diffpane.rs`: `DiffRows`, the on-demand `slint::Model`; the
  column window; `DiffPaneModel` reads the view through it.
- `crates/koopagit-dialogs/src/log.rs`, `src/filediff.rs`: move their `Highlight` in.
- `crates/koopagit-dialogs/tests/diffpane.rs`: the one by-value `set_highlight` call.
- `crates/koopagit-ui/ui/diffpane.slint`: `columns-changed()` callback and the view's calls.

## Tasks

### Task 1: the line index for long lines

Deliverable: `koopagit-core` can answer length, byte offset, display column and column-to-char
for any line in bounded time, and every `FileDiff` carries the index of its long lines.
Spec: "Very long lines: the caret" (the `linecols` module and `FileDiff::long_lines`),
Decision 6, and the `LineCols` tests.
Files: `linecols.rs`, `lib.rs`, `diffload.rs`, `viewers.rs` (`lines_diff`).
Produces: `LineCols::new(&str)`, `len()`, `byte_of(line, ch)`, `display_col(line, ch)`,
`char_at_col(line, col)`; `Line<'a> { text: &'a str, cols: Option<&'a LineCols> }` with
`len`, `byte_of`, `display_col`, `char_at_col` (index when present, a walk otherwise);
`LongLines::build(raw_left, raw_right, left, right)` and `LongLines::get(side, line)` returning
the `LongLine { line, raw, display }`; `FileDiff::raw_line_at(side, idx) -> Option<Line>` and
`FileDiff::shown_line_at(side, idx) -> Option<Line>`; `LONG_LINE_COLS`.

### Task 2: bucketed overview ruler marks

Deliverable: `ruler_marks` returns at most 400 marks, each starting on a difference row and
ending after one, and today's marks for files of up to 400 rows.
Spec: "The overview ruler", Decision 7, the ruler tests.
Files: `diffload.rs`.
Produces: `MARK_BUCKETS`; `ruler_marks` keeps its signature.

### Task 3: caret moves on long lines

Deliverable: every caret, selection and copy operation on one side costs at most the distance
moved plus one checkpoint walk, with unchanged results.
Spec: "Very long lines: the caret" (the `diffcaret.rs` list), the caret test.
Files: `diffcaret.rs`.
Produces: `SideView::line_at(i) -> Option<Line>`; `len_at`, `byte_at`, `display_col_at`,
`char_at_col_at` on `SideView`; public functions keep their signatures.

### Task 4: the on-demand row model

Deliverable: the pane's list is a `DiffRows` model that builds rows when asked, sends the
narrowest notification per change, and takes colouring by value without copying it.
Spec: "The row model", "Syntax colouring", Decisions 1 to 3, the row-contents and
range-notification tests.
Files: `diffpane.rs`, `log.rs`, `filediff.rs`, `viewers.rs`, `tests/diffpane.rs`.
Produces: `DiffRows` (`slint::Model<Data = DiffRow>`) with `set_diff(diff, view)`,
`set_view(view)`, `open_fold(i) -> Option<usize>`, `set_highlight(hl) -> bool`, read access to
the diff and view; `DiffPaneModel::set_highlight(&self, hl: Highlight)`; `diff_rows` helper
built through the same row function.

### Task 5: the column window for long lines

Deliverable: a long line sends only the columns around the visible part, and the window moves
only when the view crosses a 512-column boundary.
Spec: "Very long lines: the column window", Decisions 4 and 5, the column-window tests.
Files: `diffpane.rs`, `diffpane.slint`.
Produces: `column_window(h_offset, text_width, char_width) -> (usize, usize)`;
`DiffRows::set_window(window)` notifying shown long rows; the `columns-changed()` callback,
wired in `attach`, and a window update after `set` and `follow_caret` set `h-offset`.

## Spec coverage

- Goal 1, "The row model", notification table: Task 4.
- Goal 2, "Syntax colouring": Task 4.
- Goal 3, "the column window": Task 5. "the caret": Tasks 1 and 3.
- Goal 4, "The overview ruler": Task 2.
- "Tests": each task carries its own; the existing suites run at every task.
- "To-dos": none.
