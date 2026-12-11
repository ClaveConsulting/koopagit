# Plan: character width of the diff pane and the patch pane (#166)

## Goal

Make everything placed by column in the diff pane and the patch pane line up with the glyphs, at
every column and font size.

## Spec

`docs/superpowers/specs/2026-12-11-diff-pane-changed-character-highlights-d-design.md`. The plan
follows its sections "The change" and "Tests".

## Drift

None. The tree matches the spec's account. The `PaneText` component stays, because the diff pane
still uses it for other text.

## Global constraints

- The measured string is 10,000 zeros, built by concatenation in Slint (10, 100, 1000, 10000).
- `char-width` is within 0.5 / 4096 px of `size * 1200 / 2048` for Cascadia Code.
- The `char-width` defaults (`7px`, `8px`) and the `init` and `changed` handlers keep their
  behaviour, so `DiffPane.columns-changed()` still runs when the width changes.
- No Rust change in the panes. No new setting. No divergence to record.

## File list

- `crates/koopagit-ui/ui/diffpane.slint`: new exported `CharMeasure` component; `DiffPaneView`
  measures with it.
- `crates/koopagit-ui/ui/patchpane.slint`: `PatchPaneView` measures with `CharMeasure`.
- `crates/koopagit-dialogs/tests/diffpane.rs`: three tests for the width and the click column.

## Tasks

### Task 1: the exact character width in both panes

Deliverable: `CharMeasure` measures 10,000 characters, both panes use it, and three tests prove
the width and the click column. Implements "The change" items 1 to 4 and "Tests" 1 to 3.
Files: the three above. Produces: the exported component `CharMeasure`, with the `char-width`
output property. The tests are written first and fail on the old ten-character measurement.
