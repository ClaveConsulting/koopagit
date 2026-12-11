# KoopaGitMerge and KoopaGitUDiff view options, Phase 1: task plan

**Goal:** Build the pure parts of the view options (line-ending comparison, inline-diff mode, word wrap, the file's form, the identical-text note, the remembered options and a caret over any list of lines), with no window change.

**Spec:** `docs/superpowers/specs/2026-12-11-koopagitmerge-and-koopagitudiff-view-opt-design.md`. This build is the spec's Phase 1 of 4 ("Phase 1: the pure parts"). Phases 2 to 4 are later builds.

## Drift

- The spec's Phase 1 says "Two-way callers fill [`eol_left` / `eol_right`] from `TextFile` lines". The two-way caller, `viewers::lines_diff`, takes lines without terminators until Phase 2 changes its signature ("Line endings" in Phase 2). In this phase `lines_diff` and the other hand-built `FileDiff`s leave both vectors empty, and Phase 2 fills them.
- The spec shows the `Lines` trait with two methods, `line_at` and `rows`. The caret functions also need to map a caret row to a list row and back, to reach lines hidden in a fold (`select_all`, `clamp`, `selection_text`) and to skip padding in a copy. The trait gets these as provided methods whose defaults fit a plain list of lines (one caret row per list row, nothing hidden). `SideView` overrides them with today's fold and padding logic, so the two-way pane behaves as before.
- Upstream's `TortoiseGit\UDiffLineWrap` is stored as `UDiffLineWrap`: KoopaGit keeps keys of upstream's `TortoiseGit` root without a prefix (as `UDiffTabSize`).
- A file with NUL bytes is read as UTF-8 by `TextFile::load`, so its `form_name` encoding is "UTF-8", as the spec's "the `encoding` name" says.

## Global constraints

- `diff_lines` keeps its signature and behaviour; `merge3` and the built-in panes do not change.
- `Eol::Lf`, `Eol::CrLf` and `Eol::None` are three different terminators; whitespace and case options never touch the terminator.
- `InlineMode` default is `Word`; `Char` makes every character a token.
- `wrap_starts` runs in linear time; `width` is at least 1.
- Status texts verbatim: "UTF-8", "UTF-8 BOM", "Windows-1252", "UTF-16", "UTF-32", "CRLF", "LF".
- Identical note verbatim: "The text is identical, but the files do not match!\nThe following differences were found:", then "Whitespace changes (tabs, spaces)", "Encoding (`<left>`, `<right>`)", "Newlines", each after a line break.
- Keys and defaults: `TortoiseGitMerge\IgnoreWS` 0 (0 compare, 1 ignore all, 2 ignore changes, other compare), `TortoiseGitMerge\CaseInsensitive` 0, `TortoiseGitMerge\IgnoreEOL` 1, `TortoiseGitMerge\ViewWhitespaces` 1, `TortoiseGitMerge\DisplayBinDiff` 1, `TortoiseGitMerge\WrapLines` 0, `UDiffLineWrap` 0. A value that is not a number gives the default.
- No window, Slint or `docs/divergences.md` change in this phase.
- Every change ends with `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked` passing.

## File list

- `crates/koopagit-core/src/diff.rs`: `diff_terminated`, `InlineMode`, the mode parameter of `changed_segments` and `row_segments`.
- `crates/koopagit-core/src/diffload.rs`: `FileDiff::eol_left` / `eol_right`, filled by `file_diff`; `FileDiff::resegment`.
- `crates/koopagit-core/src/linecols.rs`: `wrap_starts`.
- `crates/koopagit-core/src/textfile.rs`: `TextFile::encoding_name`, `eol_name`, `form_name`.
- `crates/koopagit-core/src/mergeview.rs`: `identical_note`.
- `crates/koopagit-core/src/viewopts.rs` (new) and `lib.rs`: `MergeViewOptions`, its keys, `udiff_wrap` and `set_udiff_wrap`.
- `crates/koopagit-dialogs/src/diffcaret.rs`: the `Lines` trait; caret functions over `&impl Lines`.
- `crates/koopagit-dialogs/src/diffpane.rs`: imports the trait; passes closures where a function item no longer fits.
- `crates/koopagit-dialogs/src/viewers.rs`, `filediff.rs`, `log.rs`: pass `InlineMode::Word` and the new `FileDiff` fields where they build diffs.

## Tasks

### Task 1: line-ending comparison
Deliverable: `diff_terminated` compares terminators when `ignore_eol` is false, and `file_diff` records each line's terminator. Spec: Phase 1 "Line-ending comparison" and "Line endings in `FileDiff`". Files: diff.rs, diffload.rs, and the `FileDiff` builders in koopagit-dialogs. Produces: `diff::diff_terminated(a: &[(&str, Eol)], b: &[(&str, Eol)], o: &DiffOptions) -> Vec<Edit>`; `FileDiff::eol_left` and `eol_right: Vec<Eol>`.

### Task 2: inline diff by words or characters
Deliverable: the changed-character highlight can be computed by words or by characters, and a shown diff can switch without diffing again. Spec: Phase 1 "Inline diff by words or by characters". Files: diff.rs, diffload.rs, viewers.rs. Produces: `diff::InlineMode { Word, Char }` (default `Word`); `changed_segments(left, right, mode)`; `row_segments(rows, left, right, mode)`; `FileDiff::resegment(&mut self, mode: InlineMode)`.

### Task 3: word wrap
Deliverable: `wrap_starts` gives the screen-row starts of a line. Spec: Phase 1 "Word wrap". Files: linecols.rs. Produces: `linecols::wrap_starts(display: &str, width: usize) -> Vec<usize>`.

### Task 4: the file's form and the identical-text note
Deliverable: a file's encoding and line-ending names, and upstream's note when the text is identical but the files are not. Spec: Phase 1 "The file's form" and "The identical-text note". Files: textfile.rs, mergeview.rs. Produces: `TextFile::encoding_name(&self) -> &'static str`, `TextFile::eol_name(&self) -> Option<&'static str>`, `TextFile::form_name(&self) -> String`; `mergeview::identical_note(left: &TextFile, right: &TextFile, o: &DiffOptions) -> Option<String>`.

### Task 5: the remembered options
Deliverable: KoopaGitMerge's options and KoopaGitUDiff's wrap read from and write to upstream's keys. Spec: Phase 1 "The remembered options". Files: viewopts.rs, lib.rs. Produces: `viewopts::MergeViewOptions { whitespace, ignore_case, ignore_eol, show_whitespace, inline_diff, wrap }` with `Default`, `load(&Settings) -> Self` and `store(&self, &mut Settings)`; key constants `IGNORE_WS`, `CASE_INSENSITIVE`, `IGNORE_EOL`, `VIEW_WHITESPACES`, `DISPLAY_BIN_DIFF`, `WRAP_LINES`, `UDIFF_LINE_WRAP`; `udiff_wrap(&Settings) -> bool`, `set_udiff_wrap(&mut Settings, bool)`.

### Task 6: the caret over any list of lines
Deliverable: the caret functions work on any `Lines`, the diff pane keeps its behaviour through `SideView`, and a plain list of lines (a test implementation) gets caret moves, select-all and copy. Spec: Phase 1 "The caret over any list of lines". Files: diffcaret.rs, diffpane.rs. Produces: `diffcaret::Lines` with required `line_at(i) -> Option<Line<'_>>` and `rows() -> usize`, and provided `list_row`, `diff_row`, `pos_rows`, `row_line`, `doc_end`, `text_pos`, `text_line`; `move_caret`, `select_word`, `select_all`, `clamp`, `drawn`, `pos_at`, `selection_text` over `&impl Lines`.

## Spec coverage

- Phase 1 "Line-ending comparison", "Line endings in `FileDiff`": Task 1.
- Phase 1 "Inline diff by words or by characters": Task 2.
- Phase 1 "Word wrap": Task 3.
- Phase 1 "The file's form", "The identical-text note": Task 4.
- Phase 1 "The remembered options": Task 5.
- Phase 1 "The caret over any list of lines": Task 6.
- Tests, Phase 1: each task's own tests.
- Phases 2 to 4, "The three-way view" and the divergence rows: later builds.

## To-dos

None from this phase. The spec's to-do (revise #102's spec so its three-pane window takes these options) is due after the whole item merges.
