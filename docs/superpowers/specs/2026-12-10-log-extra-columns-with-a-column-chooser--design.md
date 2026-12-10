# Log: extra columns with a column chooser, the missing View menu entries, and the Dialogs 1 display settings

Issue: #90

## Goal

The Log shows what TortoiseGit's Log can show (`docs/spec/spec-dialogs.md` §2.2 and §2.2.1,
`docs/spec/spec-settings-remote.md` §1.7). Five parts, in one branch:

1. **Columns** (`log.slint`, `log.rs`, new `logcolumns.rs`): the revision list gains the Actions,
   Email, Commit Name, Commit Email, Commit Date, Bug-ID and SVN Rev columns. A right-click on the
   list header opens a column chooser. Visibility, order and widths are saved with upstream's keys.
2. **Actions data** (`log.rs`, `crates/koopagit-core/src/log.rs`): the A/M/D/R/conflict marks
   of each drawn row load in the background, only while the column is shown.
3. **View menu** (`log.slint`, `log.rs`): "Hide Unrelated Changed Paths", "Gray Unrelated Changed
   Paths" and "Show Unversioned Files" act on the changed-files list.
4. **Gravatar** (`log.slint`, new `gravatar.rs`): the author's picture to the right of the message
   pane, downloaded off the UI thread and cached, and never downloaded while the View menu's
   "Gravatar" check is off.
5. **Display settings** (`log.rs`, `format.rs`, `filelist.rs`, `crates/koopagit-core/src/log.rs`,
   `settings/pages.rs`): the Dialogs 1 keys that are saved but not read today take effect, and
   `EnableLogCache` is hidden.

Rows are still built on demand from the loaded entries (the #29 model, `LogRows::row_data`). The
column state, the settings-to-format mapping and every parser are pure functions with unit tests.

Out of scope:

- "View Patch" in the View menu. KoopaGit's Log has its diff column instead (the "Log diff column"
  row in `docs/divergences.md`).
- Tooltips on list cells (upstream's Actions and Date tooltips). Slint list rows have no
  per-cell tooltip; this is recorded with the Actions row in `docs/divergences.md`.
- Highlighting filter matches in the Message column. KoopaGit does not highlight matches today.
- The column chooser for the other log lists (Sync In/Out, Rebase, RefLog). Each has its own
  container upstream and keeps its fixed columns here.
- The working-tree row's "N files changed" body text and the rounded "has tracking" look of
  ref labels.
- Mailmap in the Sync, RefLog and Browse References lists. Only the Log applies it here.
- A persistent log cache.

Upstream references are to TortoiseGit `master` at commit 6f26b379, read on 2026-12-10:
`src/TortoiseProc/GitLogListBase.cpp` (GLLB), `src/TortoiseProc/ColumnManager.cpp` (CM),
`src/TortoiseProc/LogDlg.cpp` (LD), `src/TortoiseProc/LoglistUtils.cpp`,
`src/TortoiseProc/GravatarPictureBox.cpp`, `src/Git/TGitPath.cpp` and
`src/Git/GitStatusListCtrl.cpp`.

## Part 1: Columns and the column chooser

### The columns

Upstream's column indexes are kept, so the saved strings use the same positions
(GLLB:321-335):

| Index | Column | Header | Shown by default | Available in the Log |
|---|---|---|---|---|
| 0 | Graph | `Graph` | yes | always |
| 1 | Rebase | `REBASE` | no | never |
| 2 | ID | `ID` | no | never |
| 3 | SHA-1 | `SHA-1` | no | always |
| 4 | Actions | `Actions` | yes | always |
| 5 | Message | `Message` | yes | always |
| 6 | Author | `Author` | yes | always |
| 7 | Date | `Date` | yes | always |
| 8 | Email | `Email` | no | always |
| 9 | Commit Name | `Commit Name` | no | always |
| 10 | Commit Email | `Commit Email` | no | always |
| 11 | Commit Date | `Commit Date` | no | always |
| 12 | Bug-ID | `Bug-ID` | yes | when `bugtraq.url` or `bugtraq.logregex` is not empty |
| 13 | SVN Rev | `SVN Rev` | yes | when `<git dir>/svn/.metadata` exists |

The default visibility mask is therefore `0x30F1` (bits 0, 4, 5, 6, 7, 12 and 13).

Cell text:

- **SHA-1**: the first 8 characters of the id, as today.
- **Email**: the author's email, without angle brackets.
- **Commit Name**, **Commit Email**: the committer's name and email.
- **Commit Date**: the committer date in the same format as Date (Part 5).
- **Bug-ID**: `BugTraq::bug_ids(&message)` (below), joined with single spaces.
- **SVN Rev**: the `<rev>` of the first line of the message that matches
  `^\s*git-svn-id:\s+(.*)@(\d+)\s([a-f\d\-]+)$` (group 2). When none matches, group 1 of
  `^\s*git-svn-id:\s(\d+)@([a-f\d\-]+)$`. Otherwise empty.
- **Actions**: Part 2.
- On the working-tree row every one of these cells is empty, except Actions.

`LogRow` in `log.slint` gains `actions: int`, `email`, `commit-name`, `commit-email`,
`commit-date`, `bug-id` and `svn-rev` (strings). `row_data` fills only the fields of shown
columns. The others stay empty, so a hidden column costs nothing.

### Bug-ID extraction

`BugTraq` in `crates/koopagit-core/src/bugtraq.rs` gains:

```rust
/// The issue ids in `message` (`ProjectProperties::FindBugID`): sorted in
/// natural order (`v2` before `v10`), without duplicates.
pub fn bug_ids(&self, message: &str) -> Vec<String>;

/// Whether the Log shows the Bug-ID column: `url` or `logregex` is set.
pub fn has_bug_id_column(&self) -> bool;
```

Rules:

- `logregex` with two lines: every match of the first expression in the message is searched
  with the second expression, and each match of the second is an id.
- `logregex` with one line: for every match, each capture group that matched and is not empty
  is an id. An expression without groups gives the whole match.
- No `logregex`, and `message` contains `%BUGID%`: the lines of the commit message that match the
  `bugtraq.message` template (the text around `%BUGID%` taken literally, `%BUGID%` as
  `([^\n]*)`) give the captured text, split at commas, each part trimmed.
- An invalid expression gives no ids.

The Log reads `Repo::bugtraq()` once when it opens, on the history worker with the first load.

### The column state: a pure module

New file `crates/koopagit-dialogs/src/logcolumns.rs`:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogColumn { Graph, Rebase, Id, Hash, Actions, Message, Author, Date, Email,
    CommitName, CommitEmail, CommitDate, BugId, SvnRev }

impl LogColumn {
    pub const ALL: [LogColumn; 14];
    pub fn index(self) -> usize;
    pub fn title(self) -> &'static str;
    /// KoopaGit's width when none is saved, in px.
    pub fn default_width(self) -> u32;
}

/// Which columns can be shown in this Log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Availability { pub bug_id: bool, pub svn_rev: bool }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnState {
    /// All 14 indexes, in display order.
    order: Vec<usize>,
    /// Bit i set: the person wants column i shown.
    visible: u32,
    /// Saved width per index; `None` means the default width.
    widths: [Option<u32>; 14],
    available: Availability,
}

impl ColumnState {
    pub const VERSION: u32 = 6;
    pub const DEFAULT_VISIBLE: u32 = 0x30F1;
    pub fn defaults(available: Availability) -> ColumnState;
    /// From the four values; any missing or malformed value, or a version
    /// other than 6, gives the defaults.
    pub fn parse(version: Option<u32>, visible: Option<u32>, widths: Option<&str>,
        order: Option<&str>, available: Availability) -> ColumnState;
    /// `(visible, widths, order)` as saved.
    pub fn serialize(&self) -> (u32, String, String);
    pub fn read(settings: &Settings, available: Availability) -> ColumnState;
    pub fn write(&self, settings: &mut Settings);
    /// The columns drawn, in display order, with their widths.
    pub fn shown(&self) -> Vec<(LogColumn, u32)>;
    /// The chooser's entries: every available column but Graph, in index order.
    pub fn choices(&self) -> Vec<(LogColumn, bool)>;
    pub fn set_shown(&mut self, column: LogColumn, shown: bool);
    /// Moves the shown column at display position `from` to `to`.
    pub fn move_shown(&mut self, from: usize, to: usize);
    pub fn set_width(&mut self, column: LogColumn, width: u32);
    pub fn is_shown(&self, column: LogColumn) -> bool;
}
```

Rules:

- A column is shown when its bit is set and it is available. Rebase and ID are never available
  in the Log. An unavailable column keeps its saved bit, so Bug-ID comes back as it was once
  bugtraq is configured again (CM `IsVisible`).
- Graph cannot be hidden: it is not in `choices`, and `set_shown(Graph, false)` does nothing.
  Message can be hidden, as upstream.
- `move_shown` moves the column inside `order` so that its position among the shown columns
  becomes `to`. Hidden columns keep their places.
- `set_width` clamps to 20..=2000 px. Graph and Message have no saved width (below).

Default widths in px: Graph from the lanes (as today, 48 to 320), SHA-1 80, Actions 90, Message
fills the rest, Author 140, Date 130, Email 180, Commit Name 140, Commit Email 180, Commit Date
130, Bug-ID 80, SVN Rev 70.

### Saved values

Upstream's keys under `StatusColumns` (CM `ReadSettings`, `WriteSettings`), with the Log's
container name `logloglist`:

| Key | Value |
|---|---|
| `StatusColumns\Version` | `6` |
| `StatusColumns\logloglistVersion` | `6` |
| `StatusColumns\logloglist` | the visibility mask, as a number |
| `StatusColumns\logloglist_Width` | 8 uppercase hex digits per index, in index order; `7FFFFFFF` means the default width |
| `StatusColumns\logloglist_Order` | 2 uppercase hex digits per index, in display order; missing indexes are appended in index order |

- When either version is not 6, every value is ignored and the defaults are used.
- Graph and Message are always written as `7FFFFFFF`.
- The values are written once, in the Log's `finish` closure on close, as upstream writes them in
  `OnDestroy`. Toggling, moving or resizing a column does not write.

### The header

`log.slint` replaces the fixed `HeaderText` row and the fixed cells with repeaters:

```slint
export struct LogColumnView { id: int, title: string, width: length }
in property <[LogColumnView]> columns;        // shown columns, display order
export struct ColumnChoice { id: int, title: string, shown: bool }
in property <[ColumnChoice]> column-choices;
callback column-resized(int /* display position */, length);
callback column-moved(int /* from */, int /* to */);
callback column-chosen(int /* id */, bool);
callback reset-columns();
```

- The header and each row use `for c in root.columns`. Each cell is a `Rectangle` whose content
  is chosen with `if c.id == …`. Graph's width is `graph-width` (as today). Message has
  `horizontal-stretch: 1` and a minimum of 100 px, and takes the width the other columns leave.
  Every other column has its `width`. When Message is hidden, an empty stretching area after the
  last column fills the row, so the other columns keep their widths.
- **Resize:** the right 6 px of every header cell except Graph and Message is a drag handle with
  the resize cursor. Dragging calls `column-resized` with the new width while the pointer moves.
- **Move:** a press on a header cell and a horizontal move of more than 4 px starts a move. A
  2 px line in `Theme.focus-ring` marks the gap where the column would land. Releasing calls
  `column-moved(from, to)`. Releasing outside the header cancels it.
- **Chooser:** a right-click on the header opens `columns-popup` at the pointer. It is a
  `PopupWindow` with a `PopupPanel`, like the View popup: a plain row "Reset columns", a
  separator line, then one `CheckBox` per entry of `column-choices`. The popup stays open after
  a checkbox, as the filter popup does. A checkbox calls `column-chosen`.
- **Reset columns** asks in the notice bar "Are you sure to reset columns?" with Yes and No
  (upstream asks in a message box). Yes gives `ColumnState::defaults`.
- `log.rs` applies each callback to its `ColumnState`, sets `columns` and `column-choices`
  from it, and calls `rows_model.reset()` when the set of shown columns changes, so `row_data`
  fills the new fields. A resize changes only `columns`.
- The View popup's "Show SHA-1 column" checkbox and `show-sha` go: the chooser replaces them.

## Part 2: Actions data

### What a cell shows

`actions` is a bit set: `1` modified (also type changes), `2` added (also copies), `4` deleted,
`8` renamed, `16` conflicted. Two special values: `-1` while loading, `-2` when the load failed.

The cell has five 16 px slots after a 5 px margin, in upstream's order: modified, added,
deleted, renamed, conflicted. A set bit draws its letter in its slot, in the file list's status
colour: `M` (`Colors.modified`), `A` (`Colors.added`), `D` (`Colors.deleted`), `R`
(`Colors.renamed`), `C` (`Colors.conflict`). An unset bit leaves its slot empty. While loading,
slot 0 shows `…` in `Colors.muted`. After a failure, slot 0 shows `!` in `Colors.conflict`.

### Where the marks come from

Upstream diffs each drawn row's commit against every parent in a background thread, newest
request first (GLLB `AsyncDiffThread`, `GitRevLoglist::SafeFetchFullInfo`). KoopaGit does the
same in batches.

In `crates/koopagit-core/src/log.rs`:

```rust
/// `git diff-tree --stdin -r -m --root --name-status -M<t>% -C<t>%`;
/// with `threshold` 0, no `-M` and `-C`.
pub fn actions_args(threshold: u32) -> Vec<String>;

/// The actions of each commit in `diff-tree --stdin` output: a line that is
/// a commit id (optionally followed by ` (from <id>)`) starts a commit, and
/// each status line ORs its letter into it. Merges get the union over all
/// parents.
pub fn parse_actions(out: &str) -> HashMap<String, Actions>;

impl Repo {
    /// The actions of `ids`, one `git diff-tree` run, ids on stdin.
    pub fn commit_actions(&self, ids: &[&str]) -> Result<HashMap<String, Actions>>;
}
```

`Actions` is a `u8` bit set with the bits above. Letters: `A` and `C` added, `M` and `T`
modified, `D` deleted, `R` renamed, `U` conflicted. The threshold is `extras::SIMILARITY` (50).

In `log.rs`:

- The Log keeps `actions: HashMap<String, Actions>` for its whole life, by commit id. Commits do
  not change, so a reload keeps it. The working-tree row's entry is cleared on every reload.
- `row_data`, when the Actions column is shown and the row's id has no entry, gives `-1` and
  adds the id to a `wanted` list (newest call first). A zero-delay `slint::Timer` started from
  `row_data` submits the wanted ids. `row_data` only borrows; it never runs git.
- A new `LatestWorker` (the actions worker) takes up to 100 ids per request and answers with a
  map. Ids git did not name get the failure value. The UI stores the results, calls
  `row_changed` for the rows on screen that got one, and submits the ids still wanted. A newer
  request replaces an older queued one, so scrolling quickly loads what is on screen now.
- The working-tree row's marks come from `repo.status(StatusOptions::default(), &[])` on the
  same worker: the OR of the entries' actions. Unversioned files do not count, as upstream.
- While the Actions column is hidden, nothing is requested and the timer is not started.

## Part 3: The View menu

`view-popup` lists, in upstream's order (LD `OnBnClickedView`):

1. "Hide Unrelated Changed Paths" (checkbox)
2. "Gray Unrelated Changed Paths" (checkbox)
3. a separator line
4. "Show Unversioned Files" (checkbox)
5. a separator line
6. "Labels" and its four checkboxes (as today)
7. a separator line
8. "Gravatar" (checkbox, Part 4)

All entries are always enabled.

### Hide and Gray Unrelated Changed Paths

- One value, `hide-paths: int`: 0 off, 1 hide, 2 gray. Every Log opens with 2 (gray), and the
  value is never saved (LD:295). A click on the checked entry sets 0. A click on the other entry
  sets that one's value. Each click reloads the selection's file list.
- It applies when exactly one row is selected, "Show Whole Project" is unchecked, and the Log was
  opened for one or more paths (`Setup.rel` not empty). Otherwise every file shows normally.
- A file is related when its path, or its old path for a rename or copy, is one of the Log's
  paths, or lies under one of them that is a folder. Folder paths are decided once in `build`
  (`workdir.join(rel).is_dir()`). A pure function decides it:

  ```rust
  /// Whether `path` (or `old_path`) lies in the Log's paths.
  pub fn is_related(path: &str, old_path: Option<&str>, filter: &[PathFilter]) -> bool;
  pub struct PathFilter { pub path: String, pub is_dir: bool }
  ```

- With 1 (hide), the worker leaves unrelated files out of the list before it picks the file to
  show and starts the line counts. So `st.files`, `st.changes`, the menus and the diff column
  see the shorter list. `LogReq` carries the value and the filter.
- With 2 (gray), unrelated rows get `FileRow.kind` 7. `FileList` draws kind 7 in
  `Colors.muted`, like unversioned rows.
- Unversioned files are never hidden or grayed.

### Show Unversioned Files

- It starts from `AddBeforeCommit` (default true), the key the Commit dialog's checkbox uses.
  `finish` writes it back on close.
- It applies only when the working-tree row alone is selected. The worker then reads the status
  with `StatusOptions::with_unversioned()`, so the list adds the unversioned files of the whole
  working tree, as the Commit dialog shows them.
- A click reloads the selection's file list.

## Part 4: Gravatar

### When a picture is fetched

- The View menu's "Gravatar" check starts from `LogDialog\ShowGravatar\<repo>` (the same
  `workdir_key` as the label keys). When that key is missing it starts from `EnableGravatar`
  (default false). `finish` writes the per-repository key on close. This is upstream's behaviour
  (LD:81-95).
- While the check is off, the picture box is not shown and nothing is fetched or read from the
  cache. With the defaults it is off, so no request ever leaves the machine.
- While it is on, an 80 × 80 px box sits to the right of the message pane, top-aligned with
  it. The message text gets the remaining width. The picture is scaled to fill the box.
- The box shows the author of the single selected commit. For no selection, several selected
  rows, the working-tree row, or an empty email it is blank, and any pending fetch is cancelled.
- While a new picture loads, the previous one stays. A failure leaves the box blank.

### The address

New file `crates/koopagit-dialogs/src/gravatar.rs`, pure parts first:

```rust
/// Lower-case hex SHA-256 of the trimmed, lower-cased email; MD5 when
/// `GravatarUseMD5` is set (default false).
pub fn email_hash(email: &str, md5: bool) -> String;

/// `template` with every `%HASH%` replaced; `None` unless the result
/// starts with `http://` or `https://` (any case).
pub fn avatar_url(template: &str, hash: &str) -> Option<String>;

/// The cache file of `hash`: `<koopagit temp dir>/gravatar/<hash>`.
pub fn cache_path(hash: &str) -> PathBuf;

/// Whether a cache file modified at `modified` is used at `now`: less than
/// 7 days old.
pub fn cache_fresh(modified: SystemTime, now: SystemTime) -> bool;
```

The template is `GravatarUrl`, default `https://gravatar.com/avatar/%HASH%?d=identicon`. The
hashes use the RustCrypto `sha2` and `md-5` crates, new dependencies of `koopagit-dialogs`.

### The fetch

A new `LatestWorker` (the picture worker) in `log.rs` takes the email:

1. It waits 500 ms, checking `is_stale` every 50 ms, so moving through the list fetches only
   where the selection stops (upstream waits 500 ms too).
2. A fresh cache file is used as it is.
3. Otherwise it runs `curl --silent --fail --location --max-time 15 --max-filesize 1048576
   --proto =http,https --proto-redir =http,https --user-agent KoopaGit --output <cache>.part
   <url>`, then renames `<cache>.part` to `<cache>`. On Windows the process gets
   `CREATE_NO_WINDOW`, as `koopagit-shell` does. A missing `curl`, a non-zero exit or a stale
   request leaves no cache file and gives a blank box.
4. It decodes the file with the `image` crate (PNG, JPEG and GIF; already in the build through
   Slint, now a direct dependency with only those formats) into a
   `slint::SharedPixelBuffer<Rgba8Pixel>`. The UI turns it into a `slint::Image` and sets
   `gravatar`.

## Part 5: Display settings

The Log reads every setting below once, when it opens.

### Font: `LogFontName`, `LogFontSize`

- The message pane always uses it, as upstream's `IDC_MSGVIEW` does. The Log uses
  `diffpane::font_setting(settings, "LogFontName", "LogFontSize", "Cascadia Code", 9.0)` and
  converts points to px (× 4/3), exactly as the Commit dialog does for its editor.
- The revision list uses it only when `LogFontForLogCtrl` is true, and the changed-files list
  only when `LogFontForFileListCtrl` is true (both default false; GLLB:294,
  `GitStatusListCtrl.cpp:289`). `FileList` gains `font-family` and `font-size` properties
  whose empty and zero defaults keep today's font.

### Dates: `LogDateFormat`, `UseSystemLocaleForDates`, `RelativeTimes`

A pure function in `format.rs` replaces the Log's `format_date` and `short_datetime` for the Log:

```rust
#[derive(Debug, Clone)]
pub struct DateFormat {
    /// `LogDateFormat`: the short date (default) or the long date.
    pub short: bool,
    /// `UseSystemLocaleForDates`: the locale's formats (default) or ISO.
    pub system_locale: bool,
    /// `RelativeTimes`.
    pub relative: bool,
    /// The locale's name, e.g. `nb_NO`; `en_US` when unknown.
    pub locale: String,
}

impl DateFormat {
    pub fn from_settings(s: &Settings) -> DateFormat;
    /// `time` in the machine's time zone (`offset` is the zone's offset at
    /// `time`, so tests are independent of the machine).
    pub fn format(&self, time: i64, offset: i32, now: i64) -> String;
}

/// The machine's UTC offset at `time`, in seconds.
pub fn local_offset(time: i64) -> i32;
```

Rules (`LoglistUtils.cpp` `FormatDateAndTime`):

- `relative` wins over the rest, with upstream's thresholds and words, checked in this order:
  at least 3 × 365 days gives `<days / 365> Years ago`; at least 60 days, `<days / 30> Months
  ago`; at least 14 days, `<days / 7> Weeks ago`; at least 2 days, `<days> Days ago`; at least
  2 hours, `<hours> Hours ago`; at least 2 minutes, `<minutes> minutes ago` (a lower-case m, as
  upstream); otherwise `<seconds> Seconds ago`, or `1 Second ago` for one second. Every other
  count is at least 2, so the other units have no singular.
- `system_locale` off: `%Y-%m-%d %H:%M:%S`, whatever `short` says.
- `system_locale` on and `short`: the locale's date (`%x`) and time (`%X`), joined by a space.
- `system_locale` on and not `short`: `%A, %-d %B %Y` with the locale's day and month names,
  then a space and `%X`.
- Times are shown in the machine's time zone, as upstream shows them. Today the Log shows each
  commit's own offset.

The locale formats come from `chrono` with its `unstable-locales` feature (glibc's locale data,
built in), and the locale name from `sys-locale` (`nb-NO` becomes `nb_NO`). Both are new direct
dependencies of `koopagit-dialogs`. An unknown locale falls back to `en_US`.

The format applies to the Date and Commit Date columns, the message pane's `Date:` line, and the
Date line of "Copy to clipboard" (`LogActions::copy_commit`). The `relative_time` helper used by
other dialogs stays as it is.

### Message pane: `AsteriskLogPrefix`, `ShowDescribe`, `ShowBranchRevisionNumber`

`details_text` takes a `DetailsOptions { asterisk, date: DateFormat }` and two optional values
from the worker, `describe: Option<String>` and `rev_no: Option<u32>`. The pane becomes:

```
SHA-1: <id>[, Branch RevNo: <n>]
[Describe: <describe>]
Author: <name> <<email>>
Date: <date>
[Committer: <name> <<email>>]
[Parent: <ids>]

[* ]<subject>
<body>

[* ]Notes:
<notes>
```

- `asterisk` (`AsteriskLogPrefix`, default true) puts `* ` before the subject line and before
  "Notes:" (LD:889-925). Copied text never has it.
- **Describe** (`ShowDescribe`, default false): when one commit row is selected, the Log worker
  runs `git describe <options> --end-of-options <id>` with the selection's files. A pure
  function builds the options:

  ```rust
  /// `DescribeStrategy` 0 none, 1 `--tags`, 2 `--all`; then `--first-parent`
  /// (`DescribeOnlyFollowFirstParent`), `--abbrev=<n>`
  /// (`DescribeAbbreviatedSize`, default 7), `--long` (`DescribeAlwaysLong`).
  pub fn describe_args(o: &DescribeOptions) -> Vec<String>;
  ```

  A failure (for example no tag is reachable) shows no `Describe:` line.
- **Branch revision number** (`ShowBranchRevisionNumber`, default false): when one commit row is
  selected and its graph node is in lane 0, the worker runs `git rev-list --count
  --first-parent --end-of-options <id> --`. The number goes after the SHA-1, as
  `SHA-1: <id>, Branch RevNo: <n>`. A failure shows "Could not get rev count" in the notice bar
  as an error. Upstream shows a message box.
- `LogReq` carries both options and whether the row is in lane 0. `LogMsg::Files` carries the
  two results with the notes. The pane is first drawn without them, as with notes today.

### The Message column: `FullCommitMessageOnLogLine`, `DrawTagsBranchesOnRightSide`, `SymbolizeRefNames`

- **Full message** (default false): when the body (the message after its first line, trimmed)
  is empty, the cell shows the subject. Otherwise the subject, a space, and the rest of the
  message after the first line break, with every `\r` and `\n` replaced by a space and the end
  trimmed (GLLB `MessageDisplayStr`). A pure function `message_cell(e, full) -> String` does it.
- **Labels on the right** (default false): the message text comes first at its full width, then
  the labels, all clipped at the column's right edge. A long message hides the labels, as
  upstream. A `labels-right: bool` property switches the order in the Message cell.
- **Symbolize ref names** (default false; GLLB:1206-1283). The history worker reads, with the
  refs, each local branch's upstream (`git for-each-ref --format=%(refname)%00%(upstream)
  refs/heads`) and the number of remotes. A pure function turns a row's labels into chips:

  ```rust
  /// The chips of one row: labels hidden by View > Labels dropped, and with
  /// `symbolize`, each local branch followed by its upstream when that points
  /// at the same commit.
  pub fn ref_chips(refs: &[RefLabel], labels: LabelFilter, symbolize: bool,
      upstreams: &HashMap<String, String>, single_remote: Option<&str>) -> Vec<ChipText>;
  pub struct ChipText { pub name: String, pub kind: RefKind, pub attached: bool }
  ```

  - A local branch whose upstream `refs/remotes/R/B` is a label of the same commit, while remote
    labels are shown: the remote label moves right after the local one, with `attached` true
    (drawn with no gap), and is not shown again. Its text is `↑/≡` when R is the only remote
    and B equals the local name, `↑/B` when R is the only remote, `R/≡` when the names are
    equal, and `R/B` otherwise.
  - Any other remote label, when there is only one remote: `R/` becomes `↑/`.
  - Tags, stashes and other refs are unchanged.
  - With `symbolize` off, the chips are today's.

  `RefChip` in `log.slint` gains `attached: bool`.

### File names: `AbbreviateRenamings`

`filelist::path_text` shows a rename or copy as `new (from old)` today. With
`AbbreviateRenamings` (default false) it shows upstream's short form
(`CTGitPath::GetAbbreviatedRename`): the longest common leading part that ends in `/`, the
longest common trailing part that starts with `/`, and the rest as `{old => new}`. For example
`long/path/{to => for}/file.txt` and `dir/{a.txt => b.txt}`. With nothing in common:
`old => new`. A pure function `abbreviated_rename(old, new) -> String` does it.

The setting is read once per process (a `OnceLock`), as upstream reads it, and applies to every
file list that uses `path_text`, as upstream's `GitStatusListCtrl` does.

### Names and emails: `UseMailmap`

- `LogOptions` in `crates/koopagit-core/src/log.rs` gains `mailmap: bool` (default false, so
  other callers are unchanged). The Log sets it from `UseMailmap` (default true).
- When it is set, the walk opens the repository's mailmap once with gix (`.mailmap`,
  `mailmap.file`, `mailmap.blob`; the gix `mailmap` feature is added) and resolves the author and
  the committer of every entry.
- Everything that reads the entries then uses the mapped values: the Author, Email, Commit Name
  and Commit Email columns, the Authors and Emails filters, the message pane, Gravatar, "Copy to
  clipboard" and Statistics.

### `EnableLogCache`

KoopaGit has no log cache, so the checkbox has nothing to switch. The Dialogs 1 page no longer
shows "Enable log cache". A stored value is kept and ignored. `docs/divergences.md` records it.

## Tests

Unit tests (pure, no repository):

- `ColumnState`: the defaults with and without Bug-ID and SVN Rev; `parse` of upstream's
  strings, of a wrong version, of a short or malformed width or order string (defaults), and of
  an order missing indexes (appended); `serialize` after `parse` gives the same strings;
  `move_shown` with hidden columns between; `set_shown(Graph, false)` does nothing; an
  unavailable column keeps its bit; `choices` lists available columns without Graph in index
  order; `set_width` clamps.
- `BugTraq::bug_ids`: one-line expression with groups and without, a two-line expression, the
  `%BUGID%` message template, natural order and duplicates, an invalid expression.
- The SVN Rev parser: both line shapes and a message without one.
- `parse_actions` and `actions_args`: added, modified, deleted, renamed with a score, copied,
  type change, unmerged; a merge with two parents gives the union; a root commit; a threshold
  of 0 drops `-M` and `-C`.
- `is_related`: a file path, a folder path, a path that only shares a prefix (`foo.c` and
  `foo.cpp`), a rename whose old path matches.
- `DateFormat::format`: ISO when the locale is off; `en_US` and `de_DE` short and long; each
  relative threshold, and one second; a fixed offset.
- `details_text`: asterisk on and off, with notes, with a describe line and a revision number.
- `describe_args`: each strategy and option.
- `message_cell`: an empty body, a body with blank lines and `\r\n`.
- `ref_chips`: one remote with the same and another branch name, two remotes, an upstream at
  another commit, remote labels hidden, symbolize off.
- `abbreviated_rename`: common prefix, common suffix, both, neither.
- `gravatar`: `email_hash` for SHA-256 and MD5 with spaces and capitals; `avatar_url` with a
  template without `%HASH%`, with two, and with a non-HTTP scheme; `cache_fresh` at 6 and 8 days.

Repository tests (temporary repos):

- `Repo::commit_actions` over an add, a change, a delete, a rename and a merge.
- The walk with `mailmap`: a `.mailmap` entry changes the author's and the committer's name and
  email; without `mailmap` they stay.

Dialog tests (`open_for_test`, as existing Log dialog tests):

- The default columns are Graph, Actions, Message, Author and Date; the chooser has no Bug-ID
  in a repo without bugtraq.
- Hiding Author, moving Date before Message and resizing Date, then closing, writes the four
  `StatusColumns\logloglist*` values; a new Log shows the same columns.
- The Actions cells of the first rows leave `-1` and get their marks without any row being
  selected.
- A Log for one folder: with gray, a file outside it has kind 7; with hide, it is not listed;
  with off, it is listed normally; with "Show Whole Project" checked, nothing is grayed.
- With the working-tree row selected and an untracked file present, the file is listed only
  while "Show Unversioned Files" is checked.
- With the Gravatar check off (the default), selecting a commit starts no picture request.
- `LogFontName` set to a family shows that family in the message pane.

## Documentation

- `docs/spec/spec-dialogs.md` §2.2.1: the chooser is a right-click on the header with "Reset
  columns", Graph cannot be hidden, and the saved keys are the `StatusColumns\logloglist*` values.
  §2.2, View menu: Hide and Gray are one setting that starts at Gray and is not saved; "Show
  Unversioned Files" uses `AddBeforeCommit`; "Gravatar" is saved per repository under
  `LogDialog\ShowGravatar\<repo>`, starting from `EnableGravatar`.
- `docs/spec/spec-settings-remote.md` §1.7: "Enable log cache" is not shown in KoopaGit.
- `docs/divergences.md`, section "Log, RefLog, Browse References, Reset", new rows:
  - **Actions column.** TortoiseGit draws five icons and shows a tooltip. KoopaGit draws the
    letters M, A, D, R and C in the status colours, without a tooltip. Reason: KoopaGit has no
    such icons, and Slint list rows have no per-cell tooltip.
  - **Message column width.** TortoiseGit saves a width for every column and scrolls the list
    sideways. KoopaGit's Message column takes the width the other columns leave, and its width
    is not saved. Reason: the list has no horizontal scrolling.
  - **Reset columns question.** Asked in the notice bar, not in a message box. Reason: Slint
    does not nest modal event loops.
  - **Unrelated changed paths.** TortoiseGit compares a file path by prefix only, so `foo.c`
    also matches `foo.cpp`. KoopaGit matches the file itself, or anything under a folder.
    Reason: the prefix match marks unrelated files as related.
  - **Gravatar download.** TortoiseGit downloads with WinInet. KoopaGit runs `curl` and shows no
    picture when `curl` is missing. It uses curl's proxy environment variables, not the Network
    page. Reason: no HTTP library in the build, and `curl` ships with Windows 10 and later,
    macOS and most Linux systems.
  - **Dates with the system locale.** TortoiseGit uses the Windows user's date and time formats
    (Control Panel). KoopaGit uses the standard formats of the system locale's name, from glibc's
    locale data, and its long date is `<weekday>, <day> <month> <year>`. Reason: one portable
    implementation for three platforms.
  - **Describe and branch revision number.** TortoiseGit computes them on the UI thread, and a
    failed count shows a message box. KoopaGit computes them on the Log's worker, and a failed
    count shows in the notice bar. Reason: the list stays responsive on large repositories.
  - **Symbolized upstream labels.** TortoiseGit draws a line arrow before `/`. KoopaGit uses the
    character `↑`. Reason: labels are text chips.
- `docs/divergences.md`, section "Settings dialog", a new row: **"Enable log cache"** is not
  shown on Dialogs 1. Reason: KoopaGit keeps no log cache, so there is nothing to switch.

## To-dos

None.

## Decisions

### Decision 1: What does the column chooser look like?

- **A popup with checkboxes, opened by a right-click on the header.** The same kind of popup as
  the View and filter menus, with "Reset columns" on top.
- **A native context menu with check marks.** Closer to upstream's menu, but the generated
  `DynMenuArea` has no checked items, so the menu template and every menu builder would change.

**Recommended:** a popup with checkboxes.
**Chosen:** a popup with checkboxes.
**Why:** the Log already shows its View, filter and Walk Behavior choices this way, and the
popup stays open while a person ticks several columns.

### Decision 2: Where is the column state saved?

- **Upstream's `StatusColumns\logloglist*` keys and value format.**
- **A KoopaGit key with its own format.** Simpler to parse, but a new name for an upstream
  setting.

**Recommended:** upstream's keys and format.
**Chosen:** upstream's keys and format.
**Why:** settings keys keep their upstream names (`CLAUDE.md`), and the format is small and
well defined.

### Decision 3: How wide is the Message column?

- **It takes the width the other columns leave.** No horizontal scrolling, as today.
- **A saved width like every other column.** Upstream's behaviour, but needs a horizontally
  scrolling list and header in Slint.

**Recommended:** the width the other columns leave.
**Chosen:** the width the other columns leave.
**Why:** the Log stretches the message today, and a sideways-scrolling header and list is a large
change for little gain. The divergence is recorded.

### Decision 4: How do the Actions marks load?

- **In batches for the drawn rows, with `git diff-tree --stdin`, on their own worker.** Only
  what is on screen, newest request first, cached by commit id.
- **With the walk (`--raw` in the history command).** One pass, but every walk pays for a diff of
  every commit, even with the column hidden, and the gix walk would need its own diff code.
- **One gix tree diff per commit on the worker.** No process, but rename and copy detection
  would need to match git's.

**Recommended:** batches for the drawn rows.
**Chosen:** batches for the drawn rows.
**Why:** it is upstream's approach (`AsyncDiffThread` for drawn rows), costs nothing while the
column is hidden, and git's own rename detection gives the same R marks as the file list.

### Decision 5: How is the Gravatar picture downloaded?

- **Run `curl`.** No new network code in the build; no picture where `curl` is missing.
- **Add an HTTP library with TLS (`ureq` with `rustls`).** Works everywhere, but adds a TLS
  stack and its build time to every binary for one optional picture.

**Recommended:** run `curl`.
**Chosen:** run `curl`.
**Why:** Gravatar is off by default, `curl` is present on every supported platform out of the
box, and the dialogs already run external programs the same way.

### Decision 6: What turns Gravatar on?

- **Upstream's way.** The View menu check, saved per repository, which starts from
  `EnableGravatar` (off).
- **`EnableGravatar` only.** The View entry would write the global setting.

**Recommended:** upstream's way.
**Chosen:** upstream's way.
**Why:** it matches TortoiseGit, and nothing is fetched unless a person turns it on, either in
Settings or in the View menu of that repository.

### Decision 7: Where are Gravatar pictures cached?

- **On disk in KoopaGit's temp folder, reused for 7 days.**
- **In memory for one Log.** Nothing left on disk, but every Log fetches again.

**Recommended:** on disk for 7 days.
**Chosen:** on disk for 7 days.
**Why:** upstream caches on disk in its temp folder. Seven days follows upstream's
seven-day file date, and a cached picture means fewer requests to the outside service.

### Decision 8: How are dates formatted with "Use system locale for date/time"?

- **chrono's built-in locale data with the system locale's name.** One portable implementation.
- **Each platform's own API** (Windows `GetDateFormatEx`, macOS `CFDateFormatter`, Linux
  `nl_langinfo`). Closest to upstream on Windows, but three implementations behind `cfg`.
- **Hide the option and always show ISO dates.** No work, but a setting upstream honours.

**Recommended:** chrono's locale data.
**Chosen:** chrono's locale data.
**Why:** it honours the setting on every platform with one tested function. The difference from
the Windows user's custom formats is recorded.

### Decision 9: Where do Describe and the branch revision number run?

- **On the Log's worker, with the selection's files and notes.**
- **On the UI thread, as upstream.** Simpler, but `git describe` can take seconds on a large
  repository.

**Recommended:** on the worker.
**Chosen:** on the worker.
**Why:** KoopaGit never blocks the Log's UI thread on git, and the notes already arrive this
way.

### Decision 10: How is the mailmap applied?

- **In the walk, with gix's mailmap, for both signatures.** Every consumer of the entries sees
  the mapped values.
- **In the row and pane text only.** Less code, but filters, Gravatar and copies would use other
  names than the list shows.

**Recommended:** in the walk.
**Chosen:** in the walk.
**Why:** upstream maps when it parses each commit, so every part of the Log agrees.

### Decision 11: What happens to "Enable log cache"?

- **Hide it from Dialogs 1 and record the divergence.**
- **Show it disabled with "(not available)".** The settings pages have no disabled state today.

**Recommended:** hide it.
**Chosen:** hide it.
**Why:** a checkbox that does nothing misleads, and the issue allows hiding with a note in
`docs/divergences.md`.

### Decision 12: Which files are "unrelated"?

- **Not the Log's file itself, and not under one of its folders**, with the old path of a rename
  counting too.
- **Upstream's prefix test.** `foo.c` would also match `foo.cpp`.

**Recommended:** the file itself or under a folder.
**Chosen:** the file itself or under a folder.
**Why:** the prefix test is a slip that marks unrelated files as related. The divergence is
recorded.

### Decision 13: Where does "Abbreviate renamings" apply?

- **Every file list that shows renames**, as upstream's shared status list control.
- **The Log only.**

**Recommended:** every file list.
**Chosen:** every file list.
**Why:** upstream reads the setting in `GitStatusListCtrl`, which every dialog's file list uses,
and KoopaGit's lists share `filelist::path_text` the same way.
