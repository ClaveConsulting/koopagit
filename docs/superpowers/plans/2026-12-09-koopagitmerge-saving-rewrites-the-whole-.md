# KoopaGitMerge: saving rewrites the whole file from a lossy decode — task plan

**Goal:** saving from KoopaGitMerge (two-way window and conflict editor) writes untouched lines
back byte for byte and refuses, before writing, anything it cannot encode.

**Spec:** `docs/superpowers/specs/2026-12-09-koopagitmerge-saving-rewrites-the-whole--design.md`

## Drift

- The spec's line numbers are from 2d9a36d and still match the tree.
- The conflict window's Ctrl+S calls `save` only while `can-save` is true
  (`crates/koopagit-ui/ui/viewers.slint`). The spec asks that Ctrl+S on a read-only conflict file
  shows the reason in the notice bar. So `ConflictViewer` gets a `read-only` property, and Ctrl+S
  also calls `save` when it is set. The Rust save handler then shows the reason and writes
  nothing. The Save button stays disabled.
- The spec does not say what `conflict::parse` returns besides the segments. It returns a
  conflict file value that holds the prefix, the usual terminator, the read-only reason and the
  segments, because `render` and the window need all of them.
- The test that a read-only left file turns off the right side cannot use real paths: test files
  live under the temp directory, which is never writable. The check is a function of the two
  "writable" flags and the two loaded files, and the test calls it directly.

## Global constraints

- `koopagit-core` stays free of GUI and OS dependencies; it gains `encoding_rs = "0.8"` only.
- Encodings: UTF-8 (pure ASCII counts) or Windows-1252 through `encoding_rs::WINDOWS_1252`.
- Read-only when the file starts with `FF FE 00 00` or `00 00 FE FF` (UTF-32), `FF FE` or
  `FE FF` (UTF-16), or holds a NUL byte. Reasons, verbatim: "it is encoded as UTF-16",
  "it is encoded as UTF-32", "it contains NUL bytes".
- Terminators: LF, CRLF, or none (last line only). A lone CR is line content.
- Usual terminator: the most common; a tie counts as LF; none when the file has no terminator.
- Copied lines take the destination's usual terminator, else the other side's, else LF.
- The destination keeps its final-newline state; an empty file takes the other side's.
- Round trip: load then save with no changes gives the same bytes for every editable file.
- Two-way status note, verbatim shape: `Right file is read-only: it is encoded as UTF-16. Block commands are off.`
- Two-way save error, verbatim shape: `C:\repo\a.txt: line 12 cannot be written in Windows-1252. Nothing was saved.`
- Conflict status, verbatim shape: `2 conflict(s), 2 unresolved. KoopaGitMerge cannot save this file: it contains NUL bytes.`
- Nothing is ever written with U+FFFD replacement characters from a decode.
- "Save all" writes both sides or neither (Decision 8).

## File list

- `crates/koopagit-core/Cargo.toml`, `Cargo.lock`: add `encoding_rs`.
- `crates/koopagit-core/src/textfile.rs` (new): a file as lines of bytes; load, decode, save.
- `crates/koopagit-core/src/lib.rs`: export `textfile`.
- `crates/koopagit-core/src/mergeview.rs`: `DiffDoc` over two text files, terminator rules.
- `crates/koopagit-core/src/conflict.rs`: parse bytes, render bytes.
- `crates/koopagit-dialogs/src/viewers.rs`: load through `textfile`, editable sides, all-or-nothing
  save, status notes, read-only conflict file.
- `crates/koopagit-ui/ui/viewers.slint`: `ConflictViewer.read-only` for Ctrl+S.
- `crates/koopagit-dialogs/tests/keyboard_viewers.rs`: Ctrl+S on a read-only conflict file.
- `docs/divergences.md`: the "File encodings and line endings" row.

## Tasks

### Task 1: the text file model

Deliverable: `koopagit_core::textfile` loads bytes into lines with their bytes, terminators and
decoded text, and saves them back, converting or refusing lines from another encoding.
Spec: "A text file as lines of bytes", Decisions 1, 2, 5 (encoder), 6, 7; tests 1 and 7, and the
encoder half of test 6.
Files: `crates/koopagit-core/Cargo.toml`, `Cargo.lock`, `textfile.rs`, `lib.rs`.
Interfaces: `Encoding` (`Utf8`, `Windows1252`, with a display name); `Eol` (`Lf`, `CrLf`,
`None`, with its bytes); `ReadOnly` (`Utf16`, `Utf32`, `Nul`, with `reason()`); `Line` with public
`text`, `bytes`, `encoding`, `eol`; `TextFile` with public `prefix`, `encoding`, `lines`,
`final_newline`, `usual_eol: Option<Eol>`, `read_only: Option<ReadOnly>`, plus
`TextFile::load(&[u8]) -> TextFile`, `texts() -> Vec<&str>` and
`to_bytes() -> Result<Vec<u8>, SaveError>`; `SaveError` (`ReadOnly(ReadOnly)` or
`Unencodable { line, encoding }`, 1-based) with a `Display` that gives the spec's wording.

### Task 2: the two-way window

Deliverable: `DiffDoc` holds two `TextFile`s and applies the terminator rules on every block
command, and `run_diff` loads through `textfile`, turns off editing when either file is read-only,
and saves all sides or none.
Spec: "The two-way diff document", "The two-way diff window", Decisions 3, 4, 5, 8; tests 2 to 6,
test 9 for `mergeview.rs`, and both new `viewers.rs` unit tests.
Files: `mergeview.rs`, `viewers.rs`.
Interfaces: `DiffDoc { left: TextFile, right: TextFile, marks, left_modified, right_modified }`,
`DiffDoc::new(TextFile, TextFile)`, `DiffDoc::from_bytes(&[u8], &[u8])`, `left_texts()` and
`right_texts()`, `left_bytes()` and `right_bytes()` returning `Result<Vec<u8>, SaveError>`.
`lines_of`, `join`, `left_text` and `right_text` go. In `viewers.rs`: `editable_sides` (writable
flags and the two files to the two editable flags), `save_sides` (doc, paths, which sides to
`Result<(), String>` with the status message), and `read_only_note`.

### Task 3: the conflict editor and the divergence record

Deliverable: the conflict editor reads and writes bytes, keeps each line's terminator, adds the
file's usual terminator after a side without one, and opens UTF-16, UTF-32 and NUL files
read-only with the reason shown; `docs/divergences.md` gets its row.
Spec: "The conflict editor", "`docs/divergences.md`", Decision 6; test 8, test 9 for
`conflict.rs`, the existing `viewers.rs` and `keyboard_viewers.rs` tests.
Files: `conflict.rs`, `viewers.rs`, `viewers.slint`, `keyboard_viewers.rs`, `docs/divergences.md`.
Interfaces: `Conflict` and `Segment::Common` hold `textfile::Line`s; `ConflictFile` with public
`prefix`, `usual_eol: Eol`, `read_only: Option<ReadOnly>`, `segments`; `parse(&[u8]) ->
ConflictFile`; `render(&ConflictFile, &[Choice]) -> Option<Vec<u8>>`; `has_conflicts` unchanged.

## Spec coverage

- Goal, "What is wrong today", "How TortoiseGitMerge does it": tasks 1 to 3 together.
- "A text file as lines of bytes" and the round-trip guarantee: task 1.
- "The two-way diff document" and "The two-way diff window": task 2.
- "The conflict editor": task 3. "`docs/divergences.md`": task 3.
- Tests 1 and 7: task 1. Tests 2 to 6 and the two new viewer tests: task 2. Test 8: task 3.
  Test 9: tasks 2 and 3.
- Out of scope and To-dos (none): nothing to build.
