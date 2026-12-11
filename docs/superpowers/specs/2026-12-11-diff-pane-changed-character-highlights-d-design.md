# Diff pane: changed-character highlights drift right along the line

Issue: #166

## Goal

In the diff pane and the patch pane, everything placed by column lines up with the glyphs it
refers to, at every column, for the default font (Cascadia Code 13 px) and for other font sizes:

- the changed-character highlights,
- the caret and the selection,
- the column a click lands on,
- the starts of syntax-coloured spans,
- the patch pane's find match.

Tests cover it.

## What is there today

Both panes measure one character of the pane font by laying out ten zeros in a hidden `Text` and
dividing its `preferred-width` by 10:

- `crates/koopagit-ui/ui/diffpane.slint`: `DiffPaneView.measured` is
  `measure.preferred-width / 10`, where `measure` is a `PaneText` with the text `"0000000000"`.
  `init` and `changed measured` copy it into `DiffPane.char-width`.
- `crates/koopagit-ui/ui/patchpane.slint`: the `measure := Text` near the end of
  `PatchPaneView` does the same with `PatchPane.font-family` and `PatchPane.font-size`, and
  copies it into `PatchPane.char-width`.

Slint 1.18 rounds a `Text`'s `preferred-width` up to a whole pixel (`i-slint-core`
`items/text.rs`: `preferred: implicit_size.width.ceil()`). Cascadia Code's advance is 1200/2048
em (every glyph of the bundled `fonts/CascadiaCode-Regular.ttf`), so 7.6172 px at 13 px. Ten
characters measure 76.17 px, which becomes 77 px, and `char-width` is 7.70 px: 0.083 px too
wide per column. That is two thirds of a character at column 64 and one whole character at
column 88.

What uses `char-width`:

- `diffpane.slint` `DiffSide`: the `segs` rectangles, the selection rectangle, the caret, the
  `x` of each `spans` entry and `col-at` (click and drag to a column). Plain text is drawn by the
  text engine, so its glyphs sit at the true advance and the overlays drift away from them.
- `diffpane.slint` `DiffPaneView`: `content-width` (the horizontal scroll range) and
  `number-width`.
- `crates/koopagit-dialogs/src/diffpane.rs`: `column_window` (which columns of a long line are
  sent to the view) and `diffcaret::h_offset_to_col` (scrolling the caret into view).
- `patchpane.slint`: the find-match rectangle (`6px + match-col * char-width`).

No other viewer measures a character this way. The Commit dialog's width marker
(`marker-measure` in `commit.slint`) measures the whole marker string once, so its error stays
under one pixel and does not grow with the column. It is left as it is.

How far the error can grow: a line of up to `LONG_LINE_COLS` (4096) columns is drawn whole from
column 0. A longer line is cut to a column window (`column_window`, 512-column chunks with one
chunk of margin each side), and each span is placed at its absolute column. Glyphs inside a span
follow the true advance from the span's start, so the drift that shows is the error per column
times the distance from the span's start, at most about 4096 columns in either case.

## The change

1. **A shared measuring component.** `diffpane.slint` exports a component `CharMeasure` that
   inherits `Text`. It is hidden (`visible: false`, `width: 0px`, `height: 0px`) and its text is
   10,000 zeros. The 10,000-character string is built in Slint by concatenation, from a
   ten-character literal in three steps of ten (`c10`, `c100`, `c1000`, then the text), so no
   long literal sits in the source. It has an `out property <length> char-width:
   self.preferred-width / 10000`. The rounding is now at most 1 px over 10,000 columns:
   0.0001 px per column, and under 0.41 px over 4096 columns.
2. **The diff pane uses it.** `DiffPaneView`'s `measure` becomes a `CharMeasure` with
   `font-family: DiffPane.font-family` and `font-size: DiffPane.font-size`. `measured` reads
   `measure.char-width`. The `init` and `changed measured` handlers stay as they are, so
   `DiffPane.columns-changed()` still runs when the width changes.
3. **The patch pane uses it.** `PatchPaneView`'s `measure` becomes a `CharMeasure` with the
   `PatchPane` font. Its `init` and `changed` handlers copy `self.char-width` into
   `PatchPane.char-width`. `patchpane.slint` already imports from `diffpane.slint`.
4. **No Rust change in the panes.** `column_window`, `h_offset_to_col` and every other reader of
   `char-width` take the more exact value as it is. The default values of the `char-width`
   properties (`7px` and `8px`) stay; they only apply before the first layout.

Nothing a person sees changes apart from the alignment. There is no new setting and no
divergence from TortoiseGit to record.

## Tests

In `crates/koopagit-dialogs/tests/diffpane.rs`, with the testing backend (which lays text out
with the real bundled font):

1. **The diff pane's character width matches the font.** For font sizes 10, 13, 17 and 24 px set
   on the `DiffPane` global of a shown `DiffViewer`, `char-width` is within 0.5 / 4096 px of
   `size * 1200 / 2048`. That bound keeps the drift under half a pixel over 4096 columns. The
   10-zero measurement fails it at 13 px (7.70 against 7.6172).
2. **The patch pane's character width matches the font.** The same check on the `PatchPane`
   global of a window that shows a `PatchPaneView` (the Changed Files dialog or the Commit
   dialog's patch view, whichever the existing tests already build), for 13 px and one other
   size.
3. **A click lands on the column under the pointer far along a line.** A diff whose changed line
   is 3000 characters long, shown at 13 px and at 17 px. The test sets `h-offset` so column 2990
   is in view, then clicks at `text-x + 2990 * advance - h-offset + 1`, where `advance` is
   `size * 1200 / 2048` (the true glyph position, not `char-width`). The caret is at column 2990.
   With the old measurement the overlays run about 250 px ahead of the glyphs there, and the
   click lands near column 2958.

The comments in the tests name where `1200 / 2048` comes from: the advance of every glyph of the
bundled Cascadia Code.

## To-dos

None.

## Decisions

### Decision 1: How does the pane find the width of one character?

- **Measure a much longer string.** Keep Slint's own layout, and make its whole-pixel rounding
  negligible by dividing over many characters.
- **Read the advance from the font in Rust.** Exact, but the font is chosen by Slint's font
  matching (any family named in Settings > Diff Viewer, with fallbacks), so Rust would have to
  find the same font file Slint uses. Slint's `font-metrics` gives ascent and descent, not the
  advance.

**Recommended:** measure a much longer string.
**Chosen:** measure a much longer string.
**Why:** it measures exactly the font Slint draws with, for any family and size, with no second
font lookup that could disagree with Slint's.

### Decision 2: How many characters are measured?

- **1,000.** Error under 0.001 px per column: up to 4 px over a 4096-column line.
- **10,000.** Error under 0.0001 px per column: under 0.41 px over 4096 columns.

**Recommended:** 10,000.
**Chosen:** 10,000.
**Why:** a line of up to 4096 columns is drawn whole, so the error must stay under a pixel over
4096 columns. Laying out 10,000 characters once per font change costs nothing a person notices.

### Decision 3: Where is the long string made?

- **In Slint, in one shared `CharMeasure` component** in `diffpane.slint`, built by
  concatenation.
- **In Rust,** set into a property of each global when the pane is attached.

**Recommended:** in Slint, in one shared component.
**Chosen:** in Slint, in one shared component.
**Why:** the width is right from the first layout, before Rust attaches, and both panes share one
definition instead of two copies of the same measuring code.

### Decision 4: How do the tests know the true width?

- **From Cascadia Code's advance, 1200/2048 em,** checked against `char-width` and used to place
  a click far along a line.
- **By reading the font file in the test** with a font-parsing dev-dependency.

**Recommended:** from Cascadia Code's advance.
**Chosen:** from Cascadia Code's advance.
**Why:** every glyph of the bundled font has that one advance, so a constant with a comment is
exact and adds no dependency. The click test then checks what a person sees, not only the
property.
