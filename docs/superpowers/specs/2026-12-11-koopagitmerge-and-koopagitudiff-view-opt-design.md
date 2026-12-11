# KoopaGitMerge and KoopaGitUDiff view options: line endings, whitespace characters, line wrap, inline-diff mode, and UDiff's commands

Issue: #103

## Goal

The viewers get the view options of TortoiseGitMerge and the commands of TortoiseGitUDiff:

1. KoopaGitMerge's two-way view can compare line endings or ignore them ("Ignore line endings",
   on by default as upstream). The status line shows each side's encoding and line-ending
   style, as upstream's status bar does.
2. "Show Whitespaces" draws spaces, tabs and line endings (Ctrl+T).
3. "Wrap long lines" wraps lines at the pane's width (Ctrl+P).
4. "Inline diff" turns the changed-character highlight on and off, and "Inline diff word-wise"
   switches it between words and characters.
5. The tab width already follows `TortoiseGitMerge\TabSize` (commit 3086e2b, with the Blame
   item #95). This item keeps it.
6. Each option is remembered under upstream's key (`TortoiseGitMerge\...`), except "Inline diff
   word-wise", which upstream does not remember either.
7. Moved-block detection, "Ignore Comments" and the regex filters are not built. Each gets a row
   in `docs/divergences.md`.
8. KoopaGitUDiff gets upstream's File menu with what KoopaGit can do (Open, Save as, Wrap long
   lines, Settings, Find, Exit), a find bar (Ctrl+F, F3, Shift+F3), a right-click menu (Copy,
   Select All, Previous file, Next file), and keys to jump between the files of a multi-file
   diff.
9. KoopaGitUDiff's text can be selected with the mouse and the keyboard and copied, with the diff
   pane's caret code.

The options of the three-way (conflict) view are not built here. The three-way window is still
to be rebuilt by #102's Phase 2 (see "The three-way view" and the To-dos).

The work has four phases, in this order. Each phase ships on its own and leaves the tree green:

- **Phase 1**: the pure parts in `koopagit-core` and `diffcaret` (no window change).
- **Phase 2**: KoopaGitMerge's two-way window: line endings, the status line, Show Whitespaces,
  the inline-diff options, remembered options.
- **Phase 3**: "Wrap long lines" in the diff pane.
- **Phase 4**: KoopaGitUDiff on the shared patch pane: caret, selection, copy, find, wrap, menus
  and file jumps.

## What is there today

Line numbers are from commit d8d2ecd.

- **Line endings are never compared.** `viewers::diff_options` sets `ignore_eol: true`
  (`crates/koopagit-dialogs/src/viewers.rs:87`). It has no effect anyway: the two-way view diffs
  `TextFile` line texts, which hold no terminator (`owned_texts`, `viewers.rs:180`). The built-in
  panes set it in `diffload::file_diff` (`crates/koopagit-core/src/diffload.rs:169`) and
  `filediff::pane_options` (`crates/koopagit-dialogs/src/filediff.rs:250`), where it trims a
  trailing `\r`.
- **No side shows its encoding or line ending.** The status line says "`<n>` difference(s)  -
  Left: `<a>` lines  Right: `<b>` lines", or "The files are identical" (`viewers.rs:528`).
- **The pane toolbar** (`crates/koopagit-ui/ui/diffpane.slint:570-640`) has ↑, ↓, ≡, a ¶
  "Whitespaces" menu (Compare whitespaces, Ignore whitespace changes, Ignore all whitespaces)
  and a ⋯ "More" menu (Ignore case, Create patch file, Save). The same pane is used by
  KoopaGitMerge, Compare Revisions and the Log. The whitespace and case choices start at
  their defaults in every window and are not saved.
- **The changed-character highlight** is always on and word-based (`diff::changed_segments` and
  `tokens`, `crates/koopagit-core/src/diff.rs:363-444`).
- **No whitespace marks and no wrapping.** Long lines scroll sideways, with a column window
  (`diffpane::column_window`) and an index for long lines (`LongLines`).
- **The tab width** follows `TortoiseGitMerge\TabSize` (`diffpane::TAB_SIZE`, `apply_font`,
  `DiffOptions::tab_size`, `FileDiff::tab_size`).
- **`diffcaret`** (`crates/koopagit-dialogs/src/diffcaret.rs`) moves a caret and a selection on
  one side of a `FileDiff` through `SideView`. Every function takes a `SideView`.
- **KoopaGitUDiff** (`run_udiff`, `viewers.rs:1722`; `UDiffViewer`,
  `crates/koopagit-ui/ui/viewers.slint:286`) is a read-only list of coloured lines with Esc and
  Ctrl+W to close, scrolling keys, Left and Right to scroll sideways, a sideways scroll bar and a
  status line. It has no menu, no selection, no copy and no find.
- **The patch pane** (`crates/koopagit-ui/ui/patchpane.slint`, `patchpane.rs`), used by Changed
  Files and the Commit dialog, draws the same coloured lines as KoopaGitUDiff. It has the find
  bar of upstream's patch view (Ctrl+F, F3 / Alt+N, Shift+F3 / Alt+P, Alt+C, Esc) and, in the
  Commit dialog's staging modes, a line selection. It has no caret, no copy and no sideways
  scrolling, and expands tabs to 4 columns (`patchpane.rs:191`).
- **The conflict editor** is still today's `ConflictViewer`. #102 merged only its Phase 1 (the
  three-way merge and the merged document in `koopagit-core`). Its Phase 2, the three-pane
  window, is not built.

## How TortoiseGitMerge and TortoiseGitUDiff do it

Read from `src/TortoiseMerge/MainFrm.cpp`, `BaseView.cpp`, `DiffData.cpp`, `DiffData.h`,
`src/Resources/TortoiseMergeENG.rc`, `src/Resources/TortoiseGitMergeRibbon.xml`,
`src/TortoiseUDiff/MainWindow.cpp` and `src/TortoiseUDiff/TortoiseUDiff.rc` upstream.

- **Where the options are.** The ribbon's View tab has a "Whitespaces" group (Show Whitespaces,
  Compare whitespaces, Ignore whitespace changes, Ignore all whitespace changes), a "Diff" group
  (Inline diff, Inline diff word-wise, Regex Filter, Ignore Comments, Ignore line endings) and a
  "View" group (bars, Wrap Lines, one-pane view, Switch left and right view, Collapse). The
  classic menu has the same items under View, except "Ignore line endings".
- **Keys.** Ctrl+T Show Whitespaces, Ctrl+P Wrap long lines (`IDR_MAINFRAME` accelerators).
- **Settings.** Each option is read when the window starts and written when it changes:

  | Option | Key | Default |
  | --- | --- | --- |
  | Whitespace | `TortoiseGitMerge\IgnoreWS` (0 compare, 1 ignore all, 2 ignore changes) | 0 |
  | Case | `TortoiseGitMerge\CaseInsensitive` | 0 |
  | Line endings | `TortoiseGitMerge\IgnoreEOL` | 1 |
  | Show Whitespaces | `TortoiseGitMerge\ViewWhitespaces` | 1 |
  | Inline diff | `TortoiseGitMerge\DisplayBinDiff` | 1 |
  | Wrap long lines | `TortoiseGitMerge\WrapLines` | 0 |
  | Inline diff word-wise | not stored (`m_bInlineWordDiff = true` at start) | on |
  | Moved blocks | `TortoiseGitMerge\ViewMovedBlocks` | 1 |
  | Ignore Comments | `TortoiseGitMerge\IgnoreComments` | 0 |

- **Comparing options** (whitespace, line endings, comments) reload the views, after
  `CheckForSave(Options)` when there are unsaved edits. **Display options** (Show Whitespaces,
  Wrap, Inline diff word-wise) only redraw.
- **Line endings.** `IgnoreEOL` sets svn's `ignore_eol_style`. With it off, lines that differ
  only in their terminator are different lines. Each view's status bar shows "Left View: " /
  "Right View: " and the file's encoding name and line-ending name ("UTF-8 BOM CRLF"), then the
  counts of removed and added lines.
- **Identical text.** When the views show no difference but the files differ in whitespace,
  encoding or line endings, a message says "The text is identical, but the files do not
  match!\nThe following differences were found:" with the lines "Whitespace changes (tabs,
  spaces)", "Encoding (`<left>`, `<right>`)" and "Newlines" that apply (`IDS_TEXTIDENTICAL_*`).
- **Show Whitespaces** (`DrawTextLine`, `DrawLineEnding`): a space is a small dot, a tab an arrow
  across its cells, and the line ending a mark after the text (CRLF a bent arrow, LF a down
  arrow), in the colour `Colors\Whitespace` (a grey). When the line ending differs from the other
  view's line on the same row, its mark sits on the inline-difference colour.
- **Wrap long lines** builds screen lines from view lines (`BuildAllScreen2ViewVector`) with
  `CStringUtils::WordWrap` at the view's width less one character. The caret moves by screen
  lines.
- **Inline diff word-wise** switches the inline diff (`svn_linediff`) between words and single
  characters. "Inline diff word-wise" is greyed while "Inline diff" is off.
- **TortoiseGitUDiff** is a read-only Scintilla view. Its only menu is File: "Open...",
  "Save", "Save as...", "Page setup...", "Print...", "Wrap long lines" (`TortoiseGit\
  UDiffLineWrap`, default off), "Dark Mode", "Settings..." (`/command:settings /page:udiff`),
  "Find", "Apply Patch..." and "Exit". Keys: Ctrl+O, Ctrl+S, Ctrl+Shift+S, Ctrl+P, Ctrl+F, F3,
  Shift+F3, Esc (hides the find bar, else exits), Ctrl+W. The find bar has "Find:", "< Previous",
  "Next >" and "Match case". Ctrl+F copies the selected text into the find box. Scintilla gives
  the caret keys, mouse selection, Ctrl+A, Ctrl+C and a right-click menu whose enabled entries
  are Copy and Select All. There is no command to jump between files.

## Phase 1: the pure parts

No window changes in this phase. Everything here has unit tests.

### Line-ending comparison (`diff.rs`)

- A new `diff::diff_terminated(a: &[(&str, Eol)], b: &[(&str, Eol)], o: &DiffOptions) ->
  Vec<Edit>` diffs lines with their terminators. Each line's text is normalized by the whitespace
  and case options as `diff_lines` does. When `o.ignore_eol` is false, the line's terminator is
  then compared too: `Eol::Lf`, `Eol::CrLf` and `Eol::None` are three different terminators. The
  whitespace and case options never apply to the terminator, so "Ignore all whitespaces" does
  not hide a CRLF / LF difference. When `o.ignore_eol` is true, the terminators are not compared.
- `diff_lines` keeps its signature and behaviour, so the three-way merge (`merge3` and its
  `NO_EOL` mark) and the built-in panes do not change.
- A row whose two lines differ only in their terminator is aligned as `Changed` with no changed
  characters.

### Line endings in `FileDiff` (`diffload.rs`)

- `FileDiff` gains `eol_left` and `eol_right: Vec<Eol>`, one terminator per line of each side.
  `file_diff` fills them from its split (a line followed by `\r\n` is `CrLf`, by `\n` is `Lf`,
  the last line without one is `None`). Two-way callers fill them from `TextFile` lines.

### Inline diff by words or by characters (`diff.rs`)

- A new `pub enum InlineMode { Word, Char }`, default `Word`.
- `changed_segments(left, right, mode)` and `row_segments(rows, left, right, mode)` take it.
  `Word` is today's tokens. `Char` makes every character a token.
- A new `FileDiff::resegment(mode)` recomputes `segments` from the rows and the display lines,
  without diffing again.

### Word wrap (`linecols.rs`)

- A new `wrap_starts(display: &str, width: usize) -> Vec<usize>` gives the char index where each
  screen row after the first starts. `width` is at least 1. A row holds at most `width` chars.
  A row breaks after the last space that fits. With no space in the row, it breaks at `width`
  chars. An empty line, or one of `width` chars or fewer, gives no break. It runs in time linear
  in the line's length, so a 100,000-char line is cheap.

### The file's form (`textfile.rs`)

- A new `TextFile::form_name()` gives upstream's status text: the encoding name, then the
  line-ending name, separated by a space.
  - Encoding: "UTF-8" (with a BOM: "UTF-8 BOM"), "Windows-1252", "UTF-16" or "UTF-32" for files
    read as those, and the `encoding` name for a file with NUL bytes.
  - Line ending: "CRLF" or "LF" from `usual_eol`. Nothing when the file has no terminator.
  - Examples: "UTF-8 BOM CRLF", "Windows-1252 LF", "UTF-8".

### The identical-text note (`mergeview.rs`)

- A new `mergeview::identical_note(left: &TextFile, right: &TextFile, o: &DiffOptions) ->
  Option<String>`, called when the diff shows no difference. It gives upstream's text, with one
  line per difference found, or `None` when there is none:
  - "Whitespace changes (tabs, spaces)" when the lines differ with `Whitespace::Compare` and the
    same case option.
  - "Encoding (`<left>`, `<right>`)" when the encoding names of `form_name` differ (a BOM counts).
  - "Newlines" when the `usual_eol` of the two files differ.
- The text is "The text is identical, but the files do not match!\nThe following differences
  were found:" followed by those lines, each after a line break.

### The remembered options (new `koopagit-core/src/viewopts.rs`)

```rust
pub struct MergeViewOptions {
    pub whitespace: Whitespace,   // TortoiseGitMerge\IgnoreWS
    pub ignore_case: bool,        // TortoiseGitMerge\CaseInsensitive
    pub ignore_eol: bool,         // TortoiseGitMerge\IgnoreEOL
    pub show_whitespace: bool,    // TortoiseGitMerge\ViewWhitespaces
    pub inline_diff: bool,        // TortoiseGitMerge\DisplayBinDiff
    pub wrap: bool,               // TortoiseGitMerge\WrapLines
}
```

- `MergeViewOptions::load(&Settings)` reads each key with upstream's default (the table above). A
  value that is not a number gives the default. `IgnoreWS` maps 0 to `Compare`, 1 to
  `IgnoreAll`, 2 to `IgnoreChanges` and anything else to `Compare`. A boolean key is on when its
  number is not 0.
- `MergeViewOptions::store(&self, &mut Settings)` writes all six keys with upstream's values. The
  window saves only the key that changed, with `Settings::save_where`.
- `udiff_wrap(&Settings) -> bool` reads `UDiffLineWrap` (default off), and a matching setter
  writes it.
- "Inline diff word-wise" is not in the struct: it starts on in every window, as upstream.

### The caret over any list of lines (`diffcaret.rs`)

- `diffcaret` gets a trait for "the line at list row `i`":

  ```rust
  pub trait Lines {
      /// The raw line at list row `i`, with its long-line index; `None` for padding,
      /// a fold bar or past the end.
      fn line_at(&self, i: usize) -> Option<Line<'_>>;
      /// The number of list rows.
      fn rows(&self) -> usize;
  }
  ```

- `move_caret`, `select_word`, `select_all`, `clamp`, `drawn`, `pos_at` and `selection_text` take
  `&impl Lines` instead of `&SideView`. `SideView` implements `Lines`, so the two-way pane does
  not change, and the existing tests run unchanged on it. #102's Phase 2 needs the same trait for
  its three panes.

## Phase 2: KoopaGitMerge's two-way view

### The options and the menus

- `DiffPane` gains `view-options: bool`, set only by KoopaGitMerge's two-way window, and the
  properties `ignore-eol`, `show-whitespace`, `inline-diff`, `inline-word` and `wrap`. While
  `view-options` is false, the new menu entries are hidden and the new properties keep the
  look of today (no marks, inline diff on and word-wise, no wrap). Compare Revisions and the Log
  do not change.
- The ¶ "Whitespaces" menu gets "Show Whitespaces" first, then a separator, then today's three
  whitespace entries.
- The ⋯ "More" menu becomes: "Ignore case", "Ignore line endings", separator, "Inline diff",
  "Inline diff word-wise" (disabled while "Inline diff" is off), separator, "Wrap long lines"
  (added in Phase 3), then today's "Create patch file" and "Save" with their separator.
- Each entry is checkable and shows its state.
- Keys of the KoopaGitMerge window: Ctrl+T toggles "Show Whitespaces". Ctrl+P toggles "Wrap long
  lines" (Phase 3). They work with the focus in either side or outside the pane.

### Remembered options

- The window reads `MergeViewOptions::load` before its first load. The whitespace and case
  choices now start from `IgnoreWS` and `CaseInsensitive`, not from the defaults.
- Each change of an option saves its key at once, as upstream. A save error is ignored, and the
  option still applies to the window.
- The comparing options (whitespace, case, line endings) recompute the diff from the document
  in memory, as the whitespace options do today. Unsaved block edits are kept, so there is no
  question.
- The display options (Show Whitespaces, Inline diff, Inline diff word-wise, Wrap) only redraw.
  "Inline diff word-wise" calls `FileDiff::resegment` on the shown diff.

### Line endings

- `lines_diff` takes each side's lines with their terminators and calls `diff_terminated` with
  the window's options, so "Ignore line endings" off shows a line whose terminator changed as a
  changed line. `diff_options` takes `ignore_eol` from the option instead of `true`.
- The status line becomes:
  `<n> difference(s)  -  Left View: <form>, <a> lines  -  Right View: <form>, <b> lines`, with
  `<form>` from `form_name` of the side's document as it is now. With no difference, it starts
  with "The files are identical" instead. The read-only note follows as today.
- After a load and after a comparing option changes, when the diff shows no difference and
  `identical_note` gives a text, the notice bar shows it (not as an error) with one button
  "OK", which hides it. The exit question and the large-file question take the notice bar
  first, as they do today.

### Show Whitespaces

- A pure `diffpane::whitespace_marks(raw: &str, eol: Eol, tab: usize, window: Cols) ->
  Vec<WsMark>` gives the marks of the columns in the window. A `WsMark` has a display column
  and a kind:
  - a space: `·` in its cell;
  - a tab: `→` in the tab's first cell;
  - the line ending, in the cell after the text: `↵` for CRLF, `↓` for LF, nothing for `None`.
- `DiffRow` gains the marks of each side. They are drawn over the text cells in a new theme
  colour `diff-whitespace`: Dark `#e3e4e229`, Light `#33333333`, Classic `#808080`.
- When "Inline diff" is on and the row's two line endings differ (both present), the line-ending
  mark sits on the changed-character colour of its side, as upstream.
- Padding rows and fold bars have no marks.

### Inline diff

- "Inline diff" off hides the changed-character backgrounds. The line backgrounds stay.
- "Inline diff word-wise" on is today's highlight. Off highlights single characters.

## Phase 3: "Wrap long lines" in the diff pane

- With wrapping on, each line is cut into screen rows by `wrap_starts`, at the side's visible
  columns less one. Each diff row takes as many list rows as its longer side needs. The shorter
  side shows nothing in the extra rows (not padding stripes). A fold bar is one row.
- The list's rows are screen rows, so every row keeps the same height and the list stays
  virtualized. The model maps a screen row to its diff row and the char range it shows.
- Resizing the window or the font, or changing the tab size, wraps again. The scroll position
  keeps the first visible diff row in view.
- While wrapping, there is no sideways scrolling: `h-offset` is 0 and the scroll bar is hidden.
- The caret and the selection still work on lines. Up and Down move to the next line, not the
  next screen row, and keep the caret's display column in the line, as today. PgUp and PgDn move by as many lines as fit. A click places the caret in the
  part of the line its screen row shows. The caret, the selection, the whitespace marks and the
  changed characters are drawn on the screen rows that hold them.
- Next / previous difference, the ruler and the `/line:` jump scroll to the first screen row of
  their diff row.

## Phase 4: KoopaGitUDiff on the patch pane

### The window

- `UDiffViewer` becomes a `MenuBar`, a `PatchPaneView` and the status line. `run_udiff` shows the
  text with `PatchPaneCtl::show_text`. The patch pane gets a constructor that has no git worker,
  for a window that only shows text.
- The pane takes its tab size from the caller: KoopaGitUDiff passes `UDiffTabSize`, Changed Files
  and the Commit dialog keep 4.
- The status line stays: "`<a>` line(s) added, `<r>` line(s) removed", or "No differences.".

### The patch pane's caret, selection and copy (every patch pane)

- Outside the staging modes, the pane has a caret and a selection, through `diffcaret`'s `Lines`
  trait over the pane's raw lines: arrows, Home, End, Ctrl+Home, Ctrl+End, PgUp, PgDn,
  Ctrl+Left and Ctrl+Right, each with Shift to extend; click, Shift+click, drag and double-click
  a word; Ctrl+A selects all; Ctrl+C and Ctrl+Insert copy the selection (`selection_text`, tabs
  kept).
- A right-click shows "Copy" (disabled with no selection) and "Select All". In KoopaGitUDiff, it
  also shows "Previous file" and "Next file" after a separator.
- In the staging modes, clicks and Shift+Up / Shift+Down keep today's line selection, and there
  is no caret.
- Sideways scrolling moves from `UDiffViewer` into the pane: Shift+wheel, the horizontal wheel
  and a scroll bar under the text. The caret's moves scroll the pane to keep the caret in view.
  Left and Right move the caret, as in upstream's Scintilla view.
- Find starts at the caret. A match becomes the selection, and the caret goes to its end. Ctrl+F
  with a selection on one line puts the selected text into the find box first. The find bar's
  keys stay as they are.

### Wrap long lines (KoopaGitUDiff)

- `PatchPane.wrap`, set only by KoopaGitUDiff, wraps each line by `wrap_starts` at the visible
  columns less one, with screen rows as in Phase 3. The caret moves by lines, as in Phase 3.
  While wrapping, there is no sideways scrolling.
- It starts from `UDiffLineWrap` and is saved at once when it changes.

### The File menu

"Open...", "Save as...", separator, "Wrap long lines" (checkable), "Settings...", separator,
"Find", separator, "Exit".

- **Open...** (Ctrl+O) asks for a file with the open dialog (filters "Patch files" `*.diff;
  *.patch` and "All files"). The file's text replaces the shown text. The title becomes
  "`<file name>` - KoopaGitUDiff", and the status line is counted again. A file that cannot be
  read leaves the text and shows "Could not open `<path>`: `<error>`" in the status line.
- **Save as...** (Ctrl+Shift+S) asks for a path with the save dialog (the same filters) and
  writes the shown text as UTF-8. An error shows "Could not save `<path>`: `<error>`" in the
  status line. Success shows "Saved `<path>`.".
- **Settings...** starts `/command:settings /page:udiff`, as KoopaGitBlame's "Settings..." does.
- **Find** opens the find bar, as Ctrl+F does.
- **Exit** closes the window. Ctrl+W and Esc (with the find bar hidden) do too.

### Jumping between files

- A pure `viewers::file_starts(lines: &[&str]) -> Vec<usize>` gives the line where each file of
  the diff starts: a `diff ` line or an `Index: ` line, or a `--- ` line that does not follow one
  of those within its header (the header ends at the first `@@` line).
- Ctrl+Shift+Down and "Next file" put the caret at the start of the first file start below the
  caret line, and scroll that line to the top. Ctrl+Shift+Up and "Previous file" do the same
  with the last file start above the caret line. With no such line, nothing happens. Only
  KoopaGitUDiff has these keys.

## The three-way view

This item does not change the conflict editor. #102's Phase 2 replaces it, and its spec says
the options start at their defaults and are not saved. When that phase is built, its window
should take from this item:

- the comparing options from `MergeViewOptions` (whitespace, case, line endings), remembered as
  here, with `merge3` comparing terminators when `ignore_eol` is false;
- "Show Whitespaces" (`whitespace_marks`), "Wrap long lines" (`wrap_starts`) and the menu
  entries of Phase 2, in the same toolbar menus;
- the `Lines` trait of `diffcaret` for its three panes.

The To-dos ask a person to make this happen.

## `docs/divergences.md`

Each phase updates the rows it changes.

- **Phase 2**
  - "Diff view: VS Code-style look…": the ¶ menu has "Show Whitespaces", and ⋯ has "Ignore line
    endings", "Inline diff" and "Inline diff word-wise" in KoopaGitMerge's window. Compare
    Revisions and the Log do not show them and keep their look. Ctrl+T works in KoopaGitMerge.
  - "TortoiseGitMerge menus": the whitespace and line-ending options now exist. The context
    menu's "End of Line Style" and encoding entries (converting a file) are still missing.
  - New row "KoopaGitMerge moved blocks, Ignore Comments and regex filters": upstream detects and
    colours moved blocks (on by default), can strip comments before the diff
    (`ignorecomments.txt`) and filter lines with regexes (Configure Filter Regexes). KoopaGit has
    none of them. Reason: each needs its own engine and configuration (a moved-block search, a
    comment table per language, a filter dialog and its INI file).
  - New row "KoopaGitMerge identical-text notice": the text shows in the notice bar, not in a
    message box.
  - Keyboard row "KoopaGitMerge / KoopaGitUDiff / KoopaGitBlame": Ctrl+T exists in KoopaGitMerge.
- **Phase 3**
  - New row "KoopaGitMerge Wrap long lines": the caret moves by lines, not by screen rows, and
    the shorter side of a wrapped row shows empty rows, not padding. Reason: the caret code and
    the copied text work on lines, and the rows stay one height for the list.
  - Keyboard row: Ctrl+P exists in KoopaGitMerge.
- **Phase 4**
  - New row "KoopaGitUDiff menu": upstream's File menu without "Save", "Page setup...",
    "Print...", "Dark Mode" and "Apply Patch...". "Save" is left out because the text cannot be
    edited. There is no printing in KoopaGit. Dark mode is the Theme setting. "Apply Patch..."
    would start `koopagit-merge /diff:`, which shows this same viewer. KoopaGitUDiff adds
    "Previous file" and "Next file" (Ctrl+Shift+Up / Ctrl+Shift+Down), which upstream does not
    have; the issue asked for them.
  - Keyboard row: KoopaGitUDiff has Ctrl+O, Ctrl+Shift+S, Ctrl+F, F3, Shift+F3, the caret and
    selection keys, Ctrl+A, Ctrl+C and Ctrl+Insert. Still missing there: Ctrl+S and Ctrl+P.
  - "Viewer arrow/Home/End keys": KoopaGitUDiff moves a caret. Left and Right no longer scroll it.
  - "Compare Revisions (Changed Files): patch…": the patch pane has a caret, selection, copy and
    sideways scrolling.
  - "Conflict, UDiff and Blame viewers: colours and fonts": KoopaGitUDiff is drawn by the patch
    pane, with the same colours.

## Tests

- **Phase 1**
  - `diff_terminated`: CRLF against LF differs with `ignore_eol` false and is equal with it true;
    a last line without a terminator against the same line with LF differs; "Ignore all
    whitespaces" with `ignore_eol` false still finds a CRLF / LF difference; the rows of an
    ending-only change are `Changed` with no segments.
  - `file_diff` fills `eol_left` and `eol_right` for CRLF, LF and a missing final newline.
  - `changed_segments` in `Char` mode marks single characters ("abc" against "abd" gives `2..3`
    on both sides; in `Word` mode the whole word); `resegment` switches modes without changing
    the rows.
  - `wrap_starts`: a short line, a line exactly `width` long, a break after a space, a word
    longer than `width`, width 1, an empty line, and a 100,000-char line.
  - `form_name` for UTF-8 with and without a BOM, Windows-1252, UTF-16, a file without
    terminators, and mixed endings.
  - `identical_note` for whitespace-only, encoding-only, newline-only and combined differences,
    and `None` for identical files.
  - `MergeViewOptions`: the defaults from empty settings; each key read; the `IgnoreWS` mapping
    both ways; a value that is not a number; `store` then `load` gives the same options.
  - `diffcaret`: the existing tests pass through the trait; one test runs moves on a second
    `Lines` implementation (a plain list of lines).
- **Phase 2**
  - `whitespace_marks`: spaces, tabs at several columns, each line ending, and a column window
    that cuts the line.
  - `lines_diff` with line endings compared and ignored.
  - The status text and the identical notice as a pure function of the two documents and the
    diff.
  - `tests/keyboard_viewers.rs`: Ctrl+T toggles `show-whitespace` in `DiffViewer`, from a side
    and from outside the pane.
  - `tests/diffpane.rs`: with `view-options` false the new menu entries are hidden.
- **Phase 3**
  - The screen-row map: rows per diff row from both sides, a fold bar, a resize, and
    screen row to (diff row, char range).
  - `tests/keyboard_viewers.rs`: Ctrl+P toggles `wrap`.
- **Phase 4**
  - `file_starts` for a git diff, an svn diff with `Index:` lines, a plain `---`/`+++` diff and
    a header with both.
  - The patch pane's `Lines` view: caret moves, `select_all` and `selection_text` over patch
    lines.
  - `tests/keyboard_viewers.rs` (KoopaGitUDiff): Ctrl+O and Ctrl+Shift+S call their callbacks;
    Ctrl+F shows the find bar; F3 and Shift+F3 search; Esc hides the find bar first and closes
    the window second; Ctrl+W closes; Ctrl+A then Ctrl+C copies all lines; Ctrl+Shift+Down and
    Ctrl+Shift+Up move between files.
  - `tests/keyboard_patch.rs`: the Commit dialog's staging modes keep their line selection;
    Ctrl+C copies a caret selection outside them.

## Out of scope

- The three-way view's options (see "The three-way view").
- Moved blocks, Ignore Comments, regex filters, the line diff bar, the locator bar, one-pane
  view, switching left and right, and Collapse (KoopaGit's fold button stays).
- Changing a file's encoding or line endings from the view.
- The display options in Compare Revisions and the Log.
- Printing, and KoopaGitUDiff's "Save", "Dark Mode" and "Apply Patch...".

## To-dos

- **Make sure the three-way window takes these options.** Check that #102's Phases 2 and 3 are
  still queued. #102 may have closed when its Phase 1 merged. Then revise #102's spec so its
  three-pane window reads `MergeViewOptions` and offers the menu entries listed in "The
  three-way view", instead of starting the options at their defaults. Who: the item's owner.
  When: after this item merges. Until then, the conflict editor has none of these options.

## Decisions

### Decision 1: Does this item add the options to the conflict editor?

- **No. The two-way view and KoopaGitUDiff get them now, and #102's Phase 2 takes them up.** The
  shared parts (`MergeViewOptions`, `whitespace_marks`, `wrap_starts`, the `Lines` trait) are
  built so that window can reuse them.
- **Yes, on today's `ConflictViewer`.** It is a plain list that #102's Phase 2 replaces, so the
  work would be thrown away.
- **Build #102's Phase 2 here first.** It is a separate approved spec of its own size.

**Recommended:** the two-way view now, and the three-way view through #102's Phase 2.
**Chosen:** the two-way view now, and the three-way view through #102's Phase 2.
**Why:** the issue expected #102 to restructure the views first, but only its core phase is
merged. Building on the window it will replace wastes the work.

### Decision 2: Where do the new options go in KoopaGitMerge's window?

- **In the pane toolbar's ¶ and ⋯ menus, beside the whitespace options.** The issue asks for
  this, and the window has no menu bar.
- **A new View menu bar, as upstream's classic menu.** A second place for options next to the
  toolbar, which already replaced upstream's buttons.

**Recommended:** the toolbar menus.
**Chosen:** the toolbar menus.
**Why:** the issue names the toolbar's menus, and the ¶ menu matches upstream's "Whitespaces"
group, with "Show Whitespaces" first.

### Decision 3: Do Compare Revisions and the Log get the new options?

- **No. A `view-options` flag shows them only in KoopaGitMerge's window.** The built-in panes
  keep their look.
- **Yes, from the same settings.** Show Whitespaces is on by default upstream, so every user's Log
  would suddenly show dots in every diff.

**Recommended:** KoopaGitMerge only.
**Chosen:** KoopaGitMerge only.
**Why:** the issue is about KoopaGitMerge, and the built-in panes are KoopaGit additions with
their own look. The drawing code is shared, so they can get the options later at little cost.

### Decision 4: How are line endings compared?

- **A diff of text and terminator, where LF, CRLF and none are three terminators, and the
  whitespace options never touch the terminator.** Matches svn's `ignore_eol_style` off.
- **Put the terminator into the line text.** "Ignore all whitespaces" would drop a `\r`, and the
  three-way merge already uses a trailing line feed as its "no terminator" mark.

**Recommended:** a separate terminator in a new `diff_terminated`.
**Chosen:** a separate terminator in a new `diff_terminated`.
**Why:** it keeps `diff_lines` and the merge unchanged, and the whitespace options cannot hide a
line-ending change.

### Decision 5: Where do each side's encoding and line ending show?

- **In the status line, as "Left View: UTF-8 CRLF, 120 lines", as upstream's status bar.**
- **In the pane header beside each title.** The header is shared with the built-in panes, which
  have no files to describe.

**Recommended:** the status line.
**Chosen:** the status line.
**Why:** it is where upstream shows it, and the two-way window already writes its counts there.
The identical-text notice uses the notice bar, as the window's other messages do.

### Decision 6: How are whitespace characters drawn?

- **Marks over the text cells in a new theme colour: `·` for a space, `→` for a tab, `↵` for
  CRLF and `↓` for LF.** The text and its columns stay as they are.
- **Replace the characters in the shown text.** The syntax spans, the column window and the caret
  count bytes and columns of the text, so replacing one-byte spaces with two-byte dots breaks
  them.

**Recommended:** marks over the cells.
**Chosen:** marks over the cells.
**Why:** it matches upstream's drawing and leaves the text, the copy and the caret unchanged.

### Decision 7: Which inline-diff options exist, and which are remembered?

- **"Inline diff" (remembered in `DisplayBinDiff`) and "Inline diff word-wise" (not remembered,
  on at start), as upstream.**
- **Only the word-wise toggle, as the issue lists.** Upstream pairs it with "Inline diff", which
  costs one property.
- **Remember the word-wise toggle too.** Upstream has no key for it.

**Recommended:** both toggles, as upstream.
**Chosen:** both toggles, as upstream.
**Why:** the issue asks for upstream's keys, and "Inline diff" is upstream's switch for the same
highlight.

### Decision 8: How does "Wrap long lines" work in a virtualized list?

- **Screen rows as list rows, broken at words, with the caret moving by lines.** Rows keep one
  height. The caret code and the copied text keep working on lines.
- **One list row per line with a variable height.** The scroll math, the ruler and the keys all
  assume one row height.
- **Screen rows with the caret moving by screen rows, as upstream.** Every caret move must learn
  screen rows.

**Recommended:** screen rows, with the caret moving by lines.
**Chosen:** screen rows, with the caret moving by lines.
**Why:** it is upstream's screen-line model, without changing the caret code. The difference in
Up and Down gets a row in `docs/divergences.md`.

### Decision 9: Are moved blocks, Ignore Comments and the regex filters built?

- **No. Each gets a row in `docs/divergences.md`.**
- **Yes.** Moved blocks need a block search and colours, Ignore Comments needs upstream's
  comment table per language, and the filters need a dialog and an INI file.

**Recommended:** divergence rows.
**Chosen:** divergence rows.
**Why:** the issue says to build them only if they are small, and none of them is.

### Decision 10: What draws KoopaGitUDiff's text?

- **The shared patch pane.** It already draws the same coloured lines and has upstream's find bar.
  The caret, the copy and the sideways scrolling are then built once, for KoopaGitUDiff, Changed
  Files and the Commit dialog.
- **KoopaGitUDiff's own list, with a caret and a copied find bar.** Two lists to keep alike.

**Recommended:** the patch pane.
**Chosen:** the patch pane.
**Why:** one view of unified diffs, and upstream's patch view is a Scintilla view with the same
selection and copy as TortoiseGitUDiff.

### Decision 11: What does KoopaGitUDiff's menu hold?

- **Upstream's File menu with what KoopaGit can do: Open, Save as, Wrap long lines, Settings,
  Find, Exit; and a right-click menu with Copy and Select All (Scintilla's enabled entries).**
- **A toolbar instead.** Upstream has a menu.
- **All of upstream's entries, some disabled.** Disabled entries that never work are noise.

**Recommended:** the File menu with what works, and the right-click menu.
**Chosen:** the File menu with what works, and the right-click menu.
**Why:** it keeps upstream's order. Save, printing, Dark Mode and Apply Patch are left out for
the reasons in their divergence row.

### Decision 12: How does a person jump between the files of a diff?

- **Ctrl+Shift+Down / Ctrl+Shift+Up and "Next file" / "Previous file" in the right-click menu,
  in KoopaGitUDiff only.** These keys already step files in the diff pane.
- **In every patch pane.** The Commit dialog and Changed Files have their own file lists for
  that.

**Recommended:** KoopaGitUDiff only.
**Chosen:** KoopaGitUDiff only.
**Why:** upstream has no such command, so it is added only where the issue asks for it, with
keys people already know from the diff pane.

### Decision 13: How does the patch pane get a caret?

- **A `Lines` trait in `diffcaret`, implemented by the diff pane's `SideView` and by the patch
  pane.** #102's spec plans the same trait for its three panes.
- **A second caret module for the patch pane.** Two copies of the word moves, long-line handling
  and selection text.

**Recommended:** the `Lines` trait.
**Chosen:** the `Lines` trait.
**Why:** the issue asks for the diff pane's caret code, and #102's Phase 2 can reuse the trait.
