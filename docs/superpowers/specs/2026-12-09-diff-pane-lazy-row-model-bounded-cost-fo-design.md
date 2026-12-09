# Diff pane: lazy row model, bounded cost for very long lines, bucketed overview marks

Issue: #43

## Goal

The shared side-by-side diff pane (the built-in pane of the Log and Compare Revisions, and
KoopaGitMerge's two-way window) costs work in proportion to what is visible, not to the size of
the file:

1. The list's rows are built on demand. A fold expansion tells the list about the rows it added,
   not about every row.
2. Syntax colouring arrives without a copy of the whole colouring and without rebuilding every
   row.
3. A very long single line (a 900 KB minified file passes the 1 MB / 20,000-line cap of the
   built-in diff) does not stall the window. Only the columns around the visible part of such a
   line go to the view. A caret key on such a line does not walk the line from its start.
4. The overview ruler shows at most 400 marks.

What the user sees and does stays the same: scrolling, the fold bars, the current difference,
the ruler and its thumb, selection, caret movement, Copy, Select All, and next/previous change.
The fixes of 89e7adf, ceec95d, ba95de7 and f0f3cd3 keep working. Highlighting a huge file on the
worker thread, and the copy of each side's lines that `HighlightJob::of` makes, are out of scope.

## What is wrong today

Line numbers are from commit 50f3254.

- `crates/koopagit-dialogs/src/diffpane.rs:749` `rebuild` builds a `DiffRow` for every list row:
  two number strings, a `VecModel` of spans holding a copy of each side's text, and two
  `VecModel`s of changed-character ranges. It then replaces the whole `VecModel<DiffRow>`
  (`set_vec`). It runs on `set`, `replace`, every fold expansion (`expand_fold`, `:801`) and
  every whole-file toggle (`refresh_whole_file`, `:818`).
- `set_highlight` (`:867`) deep-clones the whole `Highlight` (`hl.clone()`, `:875`) and then
  rebuilds the spans of every list row (`:876-886`).
- `line_spans` (`:146`) collects the byte offset of every character of the line into a `Vec` for
  each coloured row, and sends the whole line to the view. `diffpane.slint:325-331` draws each
  span with one `Text` whose width is its preferred width, so the renderer shapes the whole line.
- `diffcaret.rs`: `SideView::len_at` (`:97`) counts the line's characters, `move_caret` collects
  the whole line into a `Vec<char>` for Left, Right and the word moves (`:149`, `:183`), and
  `display_col`/`char_at_col` (`diff.rs:163`, `:175`) walk from the line's start. `drawn` runs
  `display_col` for the caret and both selection ends on every key. `select_word` (`:323`)
  collects the line too, and `selection_text` (`:422`) skips characters from the start.
- `diffload.rs:161` `ruler_marks` makes one mark per run of same-kind difference rows, and
  `diffpane.slint:752-768` draws two or three rectangles per mark. A file with thousands of
  scattered changes gets thousands of marks.

## Design

### The row model (`koopagit-dialogs`, `diffpane.rs`)

A new type, `DiffRows`, implements `slint::Model<Data = DiffRow>`. `DiffPaneModel::attach` gives
the pane an `Rc<DiffRows>` (`DiffPane.rows`) in place of the `VecModel<DiffRow>`.

`DiffRows` owns what a row is built from. These fields move out of `DiffPaneModel` into it:

- the shown diff (`Rc<FileDiff>`),
- the colouring (`Highlight`),
- the view (`Vec<ViewRow>`: diff rows and fold bars),
- the column window (see "Very long lines"),
- the diff rows that hold a long line on either side, sorted (`long_rows: Vec<usize>`, built
  when a diff is set),
- a `slint::ModelNotify`.

`DiffPaneModel` reads them through methods on `DiffRows` (the view for `SideView`, `locate`,
`file_row`, the ruler fractions, the caret code). `expanded`, `whole_file`, `file`, `carets`,
`followed` and `window` stay on `DiffPaneModel`.

- `row_count` is the view's length.
- `row_data(i)` builds list row `i` from the diff, the view, the colouring and the column window:
  the same `DiffRow` that `data_row` and `view_row` build today. Nothing is cached: the list
  asks only for the rows it shows.
- `set_row_data` does nothing. The pane's rows are never written by the view.
- No `RefCell` borrow of `DiffRows` is held across a notification or a property set on the
  window, so the list may call `row_data` from inside one.

The model sends these notifications:

| Change | Notification |
| --- | --- |
| `set`, `replace`, `clear` (a new diff) | reset |
| whole-file toggled (`refresh_whole_file`) | reset |
| a fold bar at list row `i` opened, hiding `count` rows | row `i` changed, then `count - 1` rows added at `i + 1` |
| colouring arrived (`set_highlight`) | row changed, for each list row that is not a fold bar |
| the column window moved | row changed, for each list row that shows a long line |

A fold expansion no longer runs `fold` again. It replaces the one `ViewRow::Fold { first, count }`
at list row `i` with `ViewRow::Row(first)` to `ViewRow::Row(first + count - 1)` (`Vec::splice`).
This is the view `fold` would build with `first` in `expanded`, because a fold bar stands for
`count` equal rows between rows that are already shown. `first` still goes into `expanded`, so
`replace` keeps the opened folds as today. A reset is what `VecModel::set_vec` sends today, so
`set`, `replace` and the whole-file toggle behave in the list exactly as before.

`diff_rows(diff)` stays as a helper for tests (`viewers.rs` uses it). It builds every row through
the same row function as `row_data`, with no colouring and the column window at its start.

### Syntax colouring

`set_highlight` takes the colouring by value: `pub fn set_highlight(&self, hl: Highlight)`. The
callers already own theirs (`log.rs:1061` from the worker's message, `viewers.rs:262` from the
worker's result) and move it in. The length check stays: colouring computed for another diff is
dropped. The model stores it, with no copy, and notifies as in the table above. Rows are built
with colour when the list asks for them. `tests/diffpane.rs` passes its `Highlight` by value
instead of by reference; that is the only change to an existing test.

### Very long lines: the column window

A display line is **long** when it has more than `LONG_LINE_COLS = 4096` characters. (Display
lines have tabs expanded, so a character is a column.) A line of up to 4096 columns goes to the
view whole, as today, and its row does not depend on the horizontal scroll.

For a long line, `row_data` sends only the columns of the **column window**, `[start, end)`:

- `first` is the first visible column, `h_offset / char_width`, and `last` is the last one,
  `(h_offset + text_width) / char_width`, rounded up. Before the view is laid out
  (`text_width` is 0) the visible width counts as one chunk.
- `start` is `first` rounded down to a multiple of `WINDOW_CHUNK = 512`, minus one chunk, and at
  least 0. `end` is `last` rounded up to a multiple of 512, plus one chunk.
- The window therefore moves only when the visible part crosses a 512-column boundary. Between
  moves, the view scrolls over text it already has.

Inside the window:

- Spans keep their absolute column in `col`, so the view places them exactly as today. A span
  that crosses `start` or `end` is cut there.
- The spans of a coloured long line are found with a binary search on the colouring's span list
  (`partition_point` on the span end), then taken until one starts at or after `end`.
- The changed-character ranges (`lsegs`, `rsegs`) are cut to the window the same way.
- Byte offsets of the window's ends come from the line's column index (see the next section).

The view tells Rust when the window may have moved. `DiffPane` gets a new callback,
`columns-changed()`. `DiffPaneView` calls it when `DiffPane.h-offset`, its `text-width` or its
measured `char-width` change (a `property` bound to `DiffPane.h-offset` with a `changed`
handler, like `whole-file`, and a call added to the two existing `changed` handlers). Rust also
updates the window right after it sets `h-offset` itself (`follow_caret`, `set`). The handler
computes the window. When it differs from the stored one, it stores it and, for each diff row in
`long_rows`, notifies its list row as changed when the row is shown (`locate` gives `Ok`). The
number of notifications is the number of long lines that are shown. A notification builds no
row: the list asks again only for the rows it has on screen.

The horizontal scroll range does not change: `max-cols` is still the longest line, so the
scroll bar, End, Ctrl+End and the caret reach the real end of a long line.

### Very long lines: the caret

A new module in `koopagit-core`, `linecols`, indexes a long line. It has no GUI or OS
dependencies.

- `LineCols::new(line: &str)` records the line's character count and a checkpoint every
  `CHECKPOINT = 256` characters: the byte offset and the display column (tabs to 4-column
  stops, as `display_col` counts them) of that character.
- `byte_of(line, ch)`, `display_col(line, ch)` and `char_at_col(line, col)` start at the nearest
  checkpoint (a binary search for columns) and walk at most 256 characters. They return what
  `str::char_indices`, `diff::display_col` and `diff::char_at_col` return for the same inputs.
- `len()` is the character count.

`FileDiff` (`diffload.rs`) gets a field, `pub long_lines: LongLines`, with `Default`. `LongLines`
holds, per side, the line numbers of the lines whose **raw** text is over 4096 bytes, each with a
`LineCols` of its raw line and one of its display line, sorted by line number for a binary
search. `file_diff` and `viewers::lines_diff` fill it (in the Log and Compare Revisions this runs
on the worker thread, with the rest of the diff). The placeholder diffs use the default, which is
empty.

A line with no index is at most 4096 bytes, so walking it is bounded. The pane's code has one way
to ask, used for every line: a small set of functions on `SideView` (`len_at`, `byte_at`,
`display_col_at`, `char_at_col_at`) and the same for the display lines in the row model, which
use the index when the line has one and walk the line otherwise.

`diffcaret.rs` changes as follows. The caret's semantics do not change: `Pos::ch` is still a
character index into the raw line.

- `len_at`, `clamp`, `select_all` and `DocEnd` take the character count from the index.
- Left and Right step one character from the caret's byte offset (`line[b..].chars().next()`,
  `line[..b].chars().next_back()`). No `Vec<char>` is built.
- The word moves scan from the caret's byte offset: backwards with `line[..b].chars().rev()`,
  forwards with `line[b..].chars()`. Their cost is the distance moved, never the whole line.
- Home counts the leading white space by scanning from the start and stopping at the first
  character that is not white space.
- `drawn`, `xy`, `pos_at` and Up/Down/PgUp/PgDn use the index for `display_col` and
  `char_at_col`.
- `select_word` scans from the click's byte offset in both directions instead of collecting the
  line.
- `selection_text` slices the raw lines by byte offset (`byte_at`) instead of
  `chars().skip(n)` and `chars().take(n)`.

### The overview ruler

`ruler_marks` (`diffload.rs`) buckets the file into `MARK_BUCKETS = 400` equal parts:

- Diff row `i` of `n` falls in bucket `i * 400 / n` (integer division).
- A bucket's kind comes from its difference rows: only removed rows give removed (1), only added
  rows give added (2), and anything else (a changed row, or removed and added rows together)
  gives changed (3). A bucket with no difference row has no kind.
- Each run of adjacent buckets with the same kind becomes one mark. A bucket with no kind ends a
  run. The mark starts at its first difference row and ends after its last one, as fractions of
  `n`, so it covers only rows that differ.

There are at most 400 marks. A file of up to 400 rows puts each row in its own bucket, so it gets
exactly the marks it gets today: one per run of same-kind rows, with the same fractions. The core
test `ruler_marks_are_fractions` and the ruler tests in `tests/diffpane.rs` keep passing. The
view draws marks as today; `diffpane.slint` does not change for the ruler.

### Tests

The existing tests pass: `crates/koopagit-dialogs/tests/diffpane.rs` (with the one by-value
`set_highlight` call), the `diffcaret.rs` unit tests, `viewers.rs`'s `diff_row_texts`, and the
Log and Compare Revisions live tests that read `DiffPane.rows`.

New tests:

- **Row contents** (`diffpane.rs` unit tests, no window): for a folded diff with colouring and
  changed-character ranges, every `row_data(i)` of `DiffRows` equals the row the old
  `view_row(diff, hl, view[i])` builds today, compared field by field with values written in the
  test: numbers, kind, fold count, span texts, columns and classes, segment columns and lengths.
- **Range notifications** (`diffpane.rs` unit tests): `DiffRows` keeps a log of the
  notifications it sends, compiled only under `#[cfg(test)]`. Opening a fold bar of 27 rows at
  list row 8 logs "row 8 changed" and "26 rows added at 9", and nothing else. Setting a diff and
  toggling whole-file log one reset each. A colouring logs one "changed" per text row and builds
  no row. A column-window move logs only the list rows of long lines.
- **Column window** (unit): a 20,000-column line, with colouring spans every 3 columns and a
  changed range across the window's start, sends only spans and ranges inside `[start, end)`, cut
  at the ends, with absolute columns. A line of 4096 columns is sent whole whatever the scroll.
  Scrolling within one 512-column chunk does not move the window.
- **Caret on a long line** (`diffcaret.rs` unit tests): on a 100,000-character line with tabs and
  multi-byte characters, Left, Right, the word moves, Home, End, Up/Down between a long and a
  short line, `pos_at`, `select_word` and `selection_text` give the positions and texts written in
  the test. Columns in those expectations are the ones `diff::display_col` and
  `diff::char_at_col` give for the same line.
- **`LineCols`** (`koopagit-core` unit tests): for lines with tabs, multi-byte characters and no
  tabs, `byte_of`, `display_col` and `char_at_col` equal `char_indices`, `diff::display_col` and
  `diff::char_at_col` at every character and column, including the end and past the end.
- **Ruler** (`koopagit-core` unit tests): 100,000 rows with a change on every 7th row give at
  most 400 marks, each covering only difference rows; a file of 400 rows or fewer gives the same
  marks as one mark per run.

## To-dos

None.

## Decisions

### Decision 1: How does the list get its rows?

- **A model that builds rows on demand.** `DiffRows` implements `slint::Model` over the diff, the
  view and the colouring. Rows exist only while the list shows them.
- **Keep `VecModel`, update it in place.** Fold expansions insert rows with `VecModel::insert`,
  colouring uses `set_row_data`. Every row is still built and held, with its text copied.

**Recommended:** a model that builds rows on demand.
**Chosen:** a model that builds rows on demand.
**Why:** the issue asks for it. Memory and time then follow the visible rows, and the `ListView`
already instantiates only those.

### Decision 2: What does the model notify for each change?

- **The narrowest notification per change.** Fold expansion: one row changed and `count - 1`
  added. A new diff and the whole-file toggle: reset. Colouring: each text row changed. Column
  window: each long row changed.
- **Reset for everything.** Simplest, and cheap with a lazy model, but a fold expansion would
  make the list build every row on screen again.

**Recommended:** the narrowest notification per change.
**Chosen:** the narrowest notification per change.
**Why:** the issue asks that fold changes notify the affected range only. A reset for a new diff
and the whole-file toggle is what `set_vec` sends today, so the list behaves as before.

### Decision 3: How does `set_highlight` avoid the copy?

- **Take `Highlight` by value.** Both callers own theirs and move it in.
- **Take `Rc<Highlight>`.** Also no copy, but the worker's message and `LatestWorker` would
  carry an `Rc`, which is not `Send`.

**Recommended:** take `Highlight` by value.
**Chosen:** take `Highlight` by value.
**Why:** it needs no change to the workers, and only one test call changes from `&h` to `h`.

### Decision 4: How does a very long line stay cheap to draw?

- **A column window.** Only the columns around the visible part are sent; scrolling sideways
  moves the window in 512-column steps. The whole line can still be read by scrolling.
- **Truncate with an indicator.** Show the first N columns and a marker such as "…". Simpler,
  but the rest of the line cannot be read in the pane, which TortoiseGitMerge allows.

**Recommended:** a column window.
**Chosen:** a column window.
**Why:** TortoiseGitMerge draws the visible part of a long line and lets the user scroll to its
end. Truncation would be a divergence for `docs/divergences.md`.

### Decision 5: Which lines are windowed, and how wide is the window?

- **Lines over 4096 columns, a window of 512-column chunks with one chunk of margin each side.**
  Ordinary code never reaches the threshold, and a long line sends about 1,500 to 2,000 columns.
- **Window every line.** One code path, but every row would depend on the horizontal scroll, and
  every sideways scroll would touch every row.

**Recommended:** lines over 4096 columns, 512-column chunks.
**Chosen:** lines over 4096 columns, 512-column chunks.
**Why:** rows of ordinary lines stay independent of the scroll, and the window only moves when
the view crosses a chunk boundary, so ordinary horizontal scrolling causes no notifications.

### Decision 6: Where does the column index of a long line live?

- **In `FileDiff`, built with the diff.** `long_lines` is filled by `file_diff` and
  `lines_diff`, on the worker thread for the Log and Compare Revisions.
- **In the pane, built when a diff is shown.** `SideView` would get a fourth field, and all 29
  `SideView { .. }` literals in the tests would change. The index would be built on the UI
  thread.

**Recommended:** in `FileDiff`.
**Chosen:** in `FileDiff`.
**Why:** the caret code reaches it through the `diff` it already has, the existing caret tests
need no change, and the work happens off the UI thread where the diff is built.

### Decision 7: How are the ruler's marks bounded?

- **400 fixed buckets, computed once per diff.** At most 400 marks. A file of up to 400 rows gets
  exactly today's marks.
- **One bucket per pixel row of the ruler.** Closer to TortoiseGitMerge's locator bar, but Rust
  would have to recompute the marks on every resize of the window.

**Recommended:** 400 fixed buckets.
**Chosen:** 400 fixed buckets.
**Why:** a ruler is usually 400 to 1,000 pixels tall, so a bucket is one to three pixels and a
mark is at least 2 pixels high anyway. Fixed buckets need no new callback and keep small files
unchanged.
