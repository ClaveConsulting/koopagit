# KoopaGitMerge: saving rewrites the whole file from a lossy decode

Issue: #23

## Goal

Saving from KoopaGitMerge changes only the lines the user changed. This holds for the two-way
diff window (`viewers::run_diff`) and the conflict editor (`viewers::run_conflict`).

- Lines the user did not touch are written back byte for byte. This includes bytes that are not
  valid UTF-8 (Windows-1252, Shift-JIS and so on) and each line's own terminator: LF, CRLF, or
  none on the last line.
- A file with mixed line endings keeps them. A file without a final newline does not gain one.
- A file that KoopaGitMerge cannot write back safely (UTF-16, UTF-32, NUL bytes) opens read-only,
  and the window says why. Nothing is ever written with U+FFFD replacement characters in it.

Loading large or binary files off the UI thread is a separate item. This item is only about
save correctness.

## What is wrong today

Line numbers are from commit 2d9a36d.

- `crates/koopagit-dialogs/src/viewers.rs:64` `read_text` decodes every file with
  `String::from_utf8_lossy`. Every byte sequence that is not UTF-8 becomes U+FFFD, and a save
  writes U+FFFD (`EF BF BD`) in its place.
- `crates/koopagit-core/src/mergeview.rs:50` `lines_of` drops each line's `\r`.
  `mergeview.rs:170` `join` writes every line with one terminator, chosen by
  `contains("\r\n")` (`viewers.rs:173`), and always adds a final terminator. A mixed file becomes
  all CRLF, and a file without a final newline gains one.
- The conflict editor (`viewers.rs:593`, `:804`) keeps each line's terminator, because
  `conflict::parse` splits with `split_inclusive('\n')`. But it reads the file with the same lossy
  decode. `conflict::render` (`conflict.rs:139`) adds a bare `\n` after a chosen side that lacks a
  final newline, also in a CRLF file.

## How TortoiseGitMerge does it

Read from `src/TortoiseMerge/FileTextLines.cpp`, `LeftView.cpp`, `RightView.cpp` and `BaseView.cpp`
upstream:

- `CFileTextLines::Load` detects the encoding: a BOM for UTF-8, UTF-16 and UTF-32; NUL bytes as
  binary or UTF-16 without a BOM; valid UTF-8; otherwise "ASCII", decoded in an 8-bit code page.
  A binary file does not load.
- Each line stores its own ending (`EOL::LF`, `EOL::CRLF`, `EOL::CR`, and others). The last line
  of a file without a final newline has `EOL::NoEnding`, and a save writes nothing for it.
- A block copied from the other view (`UseViewBlock`, used by "Use this text block" and "Use whole
  file") takes the destination view's line ending. A line without an ending keeps none.
- `CFileTextLines::Save` writes in the encoding detected at load, with the BOM when the file had
  one.

KoopaGit follows this where it can. The differences are listed in Decisions 2, 6 and 7, and in
`docs/divergences.md`.

## Design

### A text file as lines of bytes

A new module in `koopagit-core`, `textfile`, turns a file's bytes into lines and back. It has no
GUI or OS dependencies.

- **Loading** takes the file's bytes:
  - A UTF-8 BOM (`EF BB BF`) at the start is kept apart as the file's prefix. It is not part of
    the first line's text, and a save writes it back first.
  - The encoding is **UTF-8** when the rest is valid UTF-8 (pure ASCII counts as UTF-8), and
    **Windows-1252** otherwise (Decision 2).
  - The file is **read-only** when it starts with a UTF-16 or UTF-32 BOM (`FF FE`, `FE FF`,
    `FF FE 00 00`, `00 00 FE FF`), or when it holds a NUL byte (Decision 6). A read-only file
    records the reason: "it is encoded as UTF-16", "it is encoded as UTF-32" or "it contains NUL
    bytes".
  - The bytes are split after each LF (`0A`). Each line keeps its content bytes and its
    terminator: **LF**, **CRLF** (a `0D` right before the `0A`), or **none**. Only the last line
    can have none. A lone CR is not a terminator and stays inside the line's bytes (Decision 7).
  - The file records whether it ended with a terminator (its **final-newline state**), and its
    **usual terminator**: the one most of its lines end with. A tie between LF and CRLF counts as
    LF. A file with no terminator at all has no usual terminator of its own (see below).
- **Text for display and diff.** Each line also has its decoded text, without the terminator:
  UTF-8 as is, Windows-1252 through `encoding_rs::WINDOWS_1252`. A UTF-16 file is decoded with
  `encoding_rs` (UTF-16LE or UTF-16BE, by its BOM) so the user can read it. A UTF-32 file and a
  file with NUL bytes are decoded as UTF-8 with replacement characters. That text is only shown,
  never saved.
- **Saving** builds the whole file's bytes in memory first: the prefix, then each line's content
  bytes and terminator. A line that came from a file with another encoding is converted to this
  file's encoding (Decision 5). Saving fails, and returns the 1-based line number, when a line
  holds a character this file's encoding cannot hold. Saving a read-only file fails with its
  reason. When saving fails, nothing is written.
- `koopagit-core` gets `encoding_rs = "0.8"` as a dependency. It is already in `Cargo.lock`
  through `gix-filter`, so only the lock file's dependency list for `koopagit-core` changes.

The module has a round-trip guarantee: loading any editable file and saving it with no changes
returns the same bytes. This covers invalid UTF-8, mixed terminators, a lone CR, a UTF-8 BOM and
a missing final newline.

### The two-way diff document (`mergeview::DiffDoc`)

`DiffDoc` holds two `textfile` files instead of two `Vec<String>`. The decoded text of each line
still drives the diff, the hunks, the display and "Copy", so what the user sees does not change.

Block commands (`apply`, `use_left_file`, `use_right_file`, `leave_only_marked`) move whole lines
from one side to the other: decoded text, content bytes and the encoding they are in. Each line
that lands on a side gets that side's terminator rules:

- **Copied lines take the destination's usual terminator** (Decision 3). A destination with no
  usual terminator of its own takes the other side's. When neither side has one, LF is used.
- **The destination keeps its final-newline state** (Decision 4). After a block command, every
  line except the last has a terminator. The last line has a terminator only when the destination
  file ended with one as loaded. An empty file takes the other side's final-newline state.
- **Lines that a block command did not replace keep their bytes and terminator.**

`right_text(eol)` and `left_text(eol)` are replaced by functions that return the side's bytes, or
the save error described above. The `lines_of` and `join` helpers go. The marks logic and
`hunks_of` do not change.

### The two-way diff window (`viewers::run_diff`)

- Both files load through `textfile`. `read_text` and the `eol` closure at `viewers.rs:173` go.
  A missing file still loads as an empty one, as today.
- A side is editable only when it is writable today (`p.is_file()` and not under the temp
  directory) **and** neither file is read-only for its encoding. When one file is read-only, the
  other side is not edited either, because its lines would come from text that may not be
  exact (a UTF-32 file or a file with NUL bytes is decoded with replacement characters). A side
  that is not editable gets no editing menu entries, the same as a temporary revision file today.
- When a file is read-only for its encoding, the status line adds a note after the difference
  count, for example: `Right file is read-only: it is encoded as UTF-16. Block commands are off.`
- **Save** first builds the bytes of every side it is asked to save. When any side fails, it
  writes no file. The status line then says, for example:
  `C:\repo\a.txt: line 12 cannot be written in Windows-1252. Nothing was saved.` The side stays
  modified. When every side builds, each is written with `std::fs::write`, as today. "Save all"
  therefore writes both sides or neither when one of them cannot be encoded.

### The conflict editor (`conflict` and `viewers::run_conflict`)

- `conflict::parse` takes bytes. It uses the `textfile` loading rules for the BOM prefix, the
  encoding, the read-only check and the line split. Common lines and each side's lines keep
  their bytes with their terminators. The marker labels are decoded text. Marker detection works
  on the bytes and does not change.
- `conflict::render` returns bytes: the prefix, then the lines as they were, each with its own
  terminator. When a chosen side lacks a final terminator and more output follows, it adds the
  file's usual terminator, not a bare `\n`.
- `conflict_rows` and `merged_preview` show decoded text. The preview's own marker lines use the
  file's usual terminator.
- When the file is read-only for its encoding, the window shows the file and the conflict blocks
  as today. Save stays disabled, the window never counts as modified (so closing asks nothing),
  and the status line reads, for example:
  `2 conflict(s), 2 unresolved. KoopaGitMerge cannot save this file: it contains NUL bytes.`
  Ctrl+S shows the same reason in the notice bar and writes nothing.
- All lines of a conflict file come from that one file, so no line is converted between encodings.

### `docs/divergences.md`

The build adds a row to the "Diff, merge and blame viewers" table:

| Area | TortoiseGit | KoopaGit | Reason |
|---|---|---|---|
| File encodings and line endings | TortoiseGitMerge reads and writes UTF-8, UTF-16 and UTF-32 (with or without a BOM) and 8-bit files in the ANSI code page. It treats CR, LF, CRLF and Unicode line breaks as line endings, and substitutes characters that the file's encoding cannot hold. | Files are UTF-8 or, when they are not valid UTF-8, Windows-1252 (for display; the bytes are kept). UTF-16 and UTF-32 files and files with NUL bytes open read-only. Only LF and CRLF end a line; a lone CR is part of the line. A save that would need a character the file's encoding cannot hold is refused, and nothing is written. Copied lines take the destination's usual line ending and the destination keeps its final-newline state, as upstream. | Writing back the bytes of untouched lines is safe on every platform without a code-page table per OS. Git also splits lines at LF only. |

### Tests

In `koopagit-core` (unit tests next to the code):

1. **Round trip.** Each sample loads and saves to the same bytes: a Windows-1252 file with `E9`
   and `80`, a Shift-JIS file, a mixed LF/CRLF file, a file without a final newline, a file with
   a lone CR, a UTF-8 file with a BOM, an empty file.
2. **Latin-1 file, one hunk from the other side.** Both sides are Windows-1252 files with
   non-ASCII bytes. One block is applied to the right. The right's bytes equal the original right
   with only that block's lines replaced by the left's bytes. No `EF BF BD` appears.
3. **Mixed LF/CRLF.** The right file mixes LF and CRLF lines, with CRLF as its usual terminator.
   A block from an LF left file lands as CRLF lines. Every other line keeps its own terminator.
4. **No final newline.** The right file lacks a final newline. A block command in the middle and
   one that replaces the last line both leave the file without a final newline. A block appended
   after the last line gives the old last line a terminator, and the new last line has none.
5. **Final newline kept.** The mirror of test 4: a file with a final newline keeps it when its
   last line is replaced by a line from a side without one.
6. **Conversion.** A UTF-8 line with `é` and `€` copied into a Windows-1252 file is written as
   `E9` and `80`. A line with `→` copied the same way makes the save fail with that line's
   number.
7. **Read-only files.** A UTF-16LE file with a BOM, a UTF-32 file and a file with a NUL byte are
   read-only with the right reason, and saving them fails. The UTF-16 file's decoded text is
   readable.
8. **Conflict in a non-UTF-8 file.** A Windows-1252 file with CRLF lines and two conflict blocks
   is resolved with Mine and Theirs-then-Mine. The rendered bytes hold the chosen lines' original
   bytes and CRLF terminators, with no `EF BF BD`. A side without a final terminator gets CRLF
   after it, not LF.
9. The existing tests in `mergeview.rs` and `conflict.rs` are kept, rewritten for byte input and
   output.

In `koopagit-dialogs`: the existing `viewers.rs` tests (`conflict_rows_and_preview` and others)
and `tests/keyboard_viewers.rs` keep passing, adapted to the new types where needed. The build
adds a unit test in `viewers.rs` for the save step of the two-way window: with one side that
cannot be encoded, saving both sides writes neither file. A second unit test checks that a read-only left file makes
the right side not editable, so the block commands are off.

## Out of scope

- Size and binary checks and loading files off the UI thread (a separate item).
- Saving UTF-16 or UTF-32 files, and choosing an encoding or line ending on save (TortoiseGitMerge's
  "Save as" options).
- Typing into the viewer. Lines still change only through block commands.
- Writing files atomically through a temporary file.

## To-dos

None.

## Decisions

### Decision 1: How does the editor keep the original bytes?

- **Each line owns its bytes and its terminator.** A loaded file is a list of lines, each with
  its content bytes, its terminator and its decoded text. Block commands move whole lines.
- **A table of byte ranges into the original buffers.** Each line points into the file it came
  from. Saves read the ranges back.

**Recommended:** each line owns its bytes and its terminator.
**Chosen:** each line owns its bytes and its terminator.
**Why:** `DiffDoc` already moves lines between two `Vec`s. Lines that own their bytes keep that
shape, and a copied line that needs another terminator or encoding is easy to rewrite. Ranges
would need both buffers to live as long as the document and a special case for every rewritten
line.

### Decision 2: How is a file that is not valid UTF-8 decoded for display and diff?

- **Windows-1252 through `encoding_rs`.** Every byte maps to its own character, so two lines with
  different bytes never compare equal.
- **Lossy UTF-8.** Every invalid sequence becomes U+FFFD, so lines that differ only in those
  bytes compare equal and the user cannot see or take the difference.
- **The system's ANSI code page,** as TortoiseGitMerge does on Windows.

**Recommended:** Windows-1252 through `encoding_rs`.
**Chosen:** Windows-1252 through `encoding_rs`.
**Why:** the decoded text is only for display and diff, because untouched bytes are written as
they are. Windows-1252 keeps every byte distinct, so the diff is exact. The ANSI code page would
put OS calls in `koopagit-core` and differs from machine to machine. A Shift-JIS file shows the
wrong characters, but it saves correctly. This is recorded in `docs/divergences.md`.

### Decision 3: Which terminator does a line copied from the other side get?

- **The destination's usual terminator.** As TortoiseGitMerge's `UseViewBlock`.
- **The line's own terminator from the source file.**

**Recommended:** the destination's usual terminator.
**Chosen:** the destination's usual terminator.
**Why:** it matches TortoiseGitMerge. It is also what users need most often: with
`core.autocrlf`, the left side is a revision with LF and the right side is a working-tree file
with CRLF, and taking a block back must not put LF lines into a CRLF file.

### Decision 4: Does a side's final newline follow the copied lines?

- **The destination keeps its own final-newline state.**
- **The last line keeps the terminator state it had in its source file.**

**Recommended:** the destination keeps its own final-newline state.
**Chosen:** the destination keeps its own final-newline state.
**Why:** the diff ignores a missing final newline, so the user never sees that difference and
cannot choose it. The issue asks that a file without a final newline does not gain one, and a
file with one should not lose it either.

### Decision 5: What happens when a copied line is in another encoding than its destination?

- **Convert it on save, and refuse the save when a character does not fit.** A UTF-8 `é` becomes
  `E9` in a Windows-1252 file. A character with no Windows-1252 form stops the save, and nothing
  is written.
- **Copy the bytes as they are.** The file then mixes two encodings.
- **Convert, and write `?` for a character that does not fit,** as TortoiseGitMerge does.

**Recommended:** convert it on save, and refuse the save when a character does not fit.
**Chosen:** convert it on save, and refuse the save when a character does not fit.
**Why:** copying bytes across encodings corrupts the line it copies, and a `?` silently changes
the user's text. The issue asks for a refusal before anything is written. Both sides are
usually versions of the same file, so this case is rare. Lines that are pure ASCII are the same
in both encodings and never fail.

### Decision 6: What does KoopaGitMerge do with UTF-16, UTF-32 and files with NUL bytes?

- **Open the side read-only and say why.** The file is shown, decoded where possible. In the
  two-way window the block commands are off for both sides, and the conflict editor cannot save
  the file.
- **Load and save UTF-16 and UTF-32,** as TortoiseGitMerge does.
- **Refuse to open the file.**

**Recommended:** open the side read-only and say why.
**Chosen:** open the side read-only and say why.
**Why:** the issue allows refusing to save these files. Saving UTF-16 needs line splitting on
16-bit units and its own tests, which is more than this item. A read-only view still lets the
user compare the files. NUL bytes without a BOM can be UTF-16 or binary. Splitting such a file at
the byte `0A` can cut a character in half, so editing it is not safe. The other side is not
edited either, because a block taken from such a file could carry wrong text. The separate item about
binary files may later refuse them earlier. This is recorded in `docs/divergences.md`.

### Decision 7: Is a lone CR a line ending?

- **No. Only LF and CRLF end a line,** and a lone CR stays inside the line's bytes.
- **Yes,** as TortoiseGitMerge does.

**Recommended:** no.
**Chosen:** no.
**Why:** git and the rest of KoopaGit's diff (`diff::split_lines`) split at LF only, so the
viewer keeps the same line numbers as the diff pane. The lone CR is still written back
unchanged. This is recorded in `docs/divergences.md`.

### Decision 8: Does "Save all" write one side when the other cannot be saved?

- **No. Both sides are built first, and nothing is written unless both succeed.**
- **Yes. Each side is written or refused on its own.**

**Recommended:** no.
**Chosen:** no.
**Why:** the issue asks for a refusal before anything is written. Building both sides in memory
first costs nothing, and the user sees one clear message with both files unchanged.
