# Conflict editor three-way view, Phase 1 — task plan

**Goal**: `koopagit-core` gains a three-way merge of BASE / MINE / THEIRS into chunks and the
merged document the conflict editor will show and edit, with block commands, text edits, undo /
redo and saving, all unit-tested and with no window change.

**Spec**: `docs/superpowers/specs/2026-12-10-conflict-editor-build-the-three-way-view-design.md`.
This build is Phase 1 ("Phase 1: the merge and the document", and the `merge3` / `mergedoc` rows
of "Tests"). Phase 2 (the three-pane window, `MergeMode::Markers`, the `docs/divergences.md` rows
and the `docs/spec/spec-merge.md` section) and Phase 3 (editing keys in the merged pane) are later
builds. `conflict::Choice`, `chosen`, `render` and `viewers::merge_files` stay until Phase 2.

## Drift

- Line numbers in the spec are from 59aedf8 and still hold at the branch base.
- `merge3` takes `&[&str]` as the spec says, so the final-newline state must travel in the text.
  A last line without a terminator is passed with `merge3::NO_EOL` (a line feed, which a line's
  text never holds) appended; `merge3::keys(&TextFile)` builds such inputs. `diff::normalize`
  keeps a trailing line feed out of the whitespace and case rules, so the marker survives every
  option. Two-way callers never pass a line feed, so they see no change.
- `conflict::ConflictFile` has no `encoding` field; it gains one (from `TextFile::load`) so
  `from_markers` can take the marker file's encoding.
- "A line from theirs takes mine's usual terminator": a theirs line without a terminator (the
  last line of theirs) keeps none, so a change of only theirs' final newline is merged as one.
  `conflict::terminated` still adds the usual terminator to such a line when lines follow it.
- Undo steps record per-chunk splices (the lines replaced and their replacements), not whole
  chunk copies, so one typed character in a large unchanged chunk costs one line.
- `replace` and the block commands take the caret before the edit as their last parameter, since
  the step records it. A block command's caret after is the start of the first chunk it changed.
- A conflicted line is `MLine::Conflicted { row }`: the chunk row it was made for. Markers write
  the mine and theirs lines of that row, so an edit that moves the line inside its chunk does not
  pair it with other lines or drop one (found in review).
- `to_bytes(false)` writes a conflicted line left over as an empty line (it acts as one).
- "An edited line keeps its terminator": when a line is split, the line holding the old line's
  end keeps its terminator and the lines before it get the usual one, so Enter at the end of a
  last line without a terminator gives a final newline, not an extra one. A changed line whose
  text and terminator end up as before keeps its bytes. Typing into a document with no merged
  line puts the lines into the first chunk (an empty one is made when there is no chunk).
- The whole-file commands take a `Side { Theirs, Mine }`, not `Use`, since the spec has only
  "use theirs' whole file" and "use mine's whole file". `merge3::merge3_files` runs `merge3` on
  three `TextFile`s through `keys`.

## Global constraints

- Conflict markers: `<<<<<<< .mine`, `=======`, `>>>>>>> .theirs`, each with the document's
  usual terminator; one marker group per run of conflicted lines in a chunk.
- The usual terminator: mine's, else theirs', else LF. The document takes mine's BOM, encoding
  and read-only state; from markers, the marker file's.
- `Both` only for an exact match of mine's and theirs' texts, whatever the options (Decision 9).
- Every block command, every `replace` and each whole-file command is one undo step; a new step
  clears redo; modified is "the current step is not the saved step".
- An edited line is UTF-8 from its text, marked edited; untouched lines keep their bytes.
- `SaveError::Unencodable` carries the 1-based merged line number.

## File list

- `crates/koopagit-core/src/merge3.rs` (new): `ChunkKind`, `Chunk`, `merge3`, `NO_EOL`, `keys`,
  with the merge tests.
- `crates/koopagit-core/src/mergedoc.rs` (new): `MLine`, `Row`, `Pos`, `Use`, `MergeDoc` with
  rows, block commands, `replace`, undo / redo, modified, `to_bytes`, `first_conflict`,
  `from_markers`, with the document tests.
- `crates/koopagit-core/src/diff.rs`: `normalize` leaves a trailing line feed untouched.
- `crates/koopagit-core/src/conflict.rs`: `ConflictFile.encoding`.
- `crates/koopagit-core/src/lib.rs`: declares the two modules.

## Tasks

### Task 1: the three-way merge

Deliverable: `merge3(base, mine, theirs, opts) -> Vec<Chunk>` merges the two histogram diffs of
base into chunks that cover all three inputs in order, joining regions that overlap or touch.

Spec: "The three-way merge", and the `merge3` row of "Tests".

Files: `merge3.rs`, `diff.rs`, `lib.rs`.

Interfaces: `ChunkKind { Unchanged, Mine, Theirs, Both, Conflict }`; `Chunk { kind, base, mine,
theirs }` with `Range<usize>` fields; `merge3(&[&str], &[&str], &[&str], &DiffOptions)`;
`NO_EOL: char`; `keys(&TextFile) -> Vec<Cow<str>>`, the texts with `NO_EOL` on an unterminated
last line.

### Task 2: the merged document and its block commands

Deliverable: `MergeDoc` built from three `TextFile`s (or a marker file) gives the merged lines,
the shared rows with padding, block state, the block and whole-file commands with undo / redo
and modified, and the saved bytes with or without conflict markers.

Spec: "The merged document" (all bullets but "Edits"), and the matching `mergedoc` tests.

Files: `mergedoc.rs`, `conflict.rs`, `lib.rs`.

Interfaces: `MLine { Text { line, edited }, Conflicted }`; `Row { theirs, mine, merged:
Option<usize>, chunk: usize }`; `Pos { line, ch }`; `Use { Theirs, Mine, MineBeforeTheirs,
TheirsBeforeMine }`. `MergeDoc::new(base, mine, theirs, &DiffOptions)`, `from_bytes`,
`from_markers(&ConflictFile)`; `chunks()`, `merged(chunk) -> &[MLine]`, `merged_len()`,
`merged_line(i)`, `merged_text(i) -> &str`, `row_count()`, `row(i) -> Row`, `chunk_of_row(i)`,
`chunk_rows(c) -> Range<usize>`, `is_resolved(c)`, `is_difference(c)`, `is_conflict(c)`,
`has_conflicts()`, `first_conflict() -> Option<usize>`; `use_block(c, Use)`, `use_rows(Range,
Use)`, `use_file(Use)`; `undo() / redo() -> Option<Pos>`, `can_undo()`, `can_redo()`,
`is_modified()`, `mark_saved()`; `to_bytes(markers) -> Result<Vec<u8>, SaveError>`; the
`base`, `mine` and `theirs` files as public fields.

### Task 3: text edits on the merged document

Deliverable: `MergeDoc::replace(from, to, text, caret) -> Pos` deletes between two positions and
inserts text with line breaks, as one undo step, with the spec's rules for conflicted lines,
new lines, terminators and deletions across chunks.

Spec: "The merged document", "Edits" and "Undo and redo", and the `replace` rows of "Tests".

Files: `mergedoc.rs`.

Interfaces: `replace(Pos, Pos, &str, Pos) -> Pos` (the caret after the inserted text);
`line_chars(i) -> usize`.

## Coverage

- "The three-way merge": Task 1. "The merged document": Tasks 2 and 3.
- "Tests", `merge3` and `mergedoc` rows: Tasks 1 to 3. The `mergeargs`, `diffcaret` and window
  rows are Phases 2 and 3.
- Phase 2, Phase 3, `docs/divergences.md`, `docs/spec/spec-merge.md`: later builds.
