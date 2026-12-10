# File lists: Last Modified, Size and LFS Lock Owner columns, sorting, and the assume-valid / skip-worktree / Merged statuses

Issue: #82

## Goal

The shared file list matches TortoiseGit's `CGitStatusListCtrl` (`docs/spec/spec-dialogs.md` §3, §2.10):

1. The list has all nine upstream columns. Each dialog shows its upstream default columns and offers its upstream allowed columns. A right-click on the header opens a column chooser. The chosen columns and their widths are saved per dialog.
2. A click on a column header sorts by that column. A second click on the same header reverses the order. The sort stays when the list reloads.
3. The status texts "Merged", "Assume valid/unchanged" and "Skip worktree" are produced.
4. Working Tree has the check box "Show ignore local changes flagged files". It lists the assume-unchanged and skip-worktree files, with the menu entries §3.4 gives them.
5. Working Tree's summary line is upstream's statistics line: `line: 12(+) 3(-) files: normal=0, non-versioned=2, ...`.
6. Changed Files, Repository Browser and Worktree List also sort on a header click.

Sorting and column state are pure logic with unit tests. With the new columns hidden, a load does no extra work, so the list keeps the speed that #42 gave it.

The issue's evidence is from commit 62a9153. It was checked again on the current `main` (4210804): the columns in `common.slint` are still fixed, `Action` still lacks the three variants, Working Tree has no such check box, and no file list sorts.

## Upstream facts this spec relies on

These were read from upstream `master` (gitlab.com/tortoisegit/tortoisegit) while writing this spec. The build adds them to `docs/spec/spec-dialogs.md` as a new §3.6 (see "Docs" below).

- **Header click** (`CGitStatusListCtrl::OnHdnItemclick`): the same column flips the direction, and a new column starts ascending. `Show()` sorts with `std::stable_sort`, so a reload keeps the sort. The sort lives on the control and is not saved in the registry. The sorted column shows an up arrow when ascending and a down arrow when descending.
- **Column chooser** (`ColumnManager::OnContextMenuHeader`, `AddMenuItem`): a right-click on the header lists columns 1 to 8 with a check mark on the visible ones. Path (column 0) is never in the menu, so it cannot be hidden. Only "relevant" columns are listed: LFS Lock Owner only when the repository uses LFS. After a separator comes `IDS_STATUSLIST_RESETCOLUMNORDER`, which asks `IDS_CONFIRMRESETCOLUMNORDER` with Yes/No first.
- **Saved layout** (`ColumnManager::WriteSettings`), under `Software\TortoiseGit\StatusColumns\`: `<Container>` is the visible-column bitmask (bit *i* = column *i*), `<Container>_Width` is 8 hex digits (`%08X`) per column with `7FFFFFFF` for "not set by the user", `<Container>_Order` is the column order, and `<Container>Version` is 7.
- **Each dialog's `Init` call** (default columns, container name, allowed columns):

  | Dialog | Container | Default columns besides Path | Allowed columns |
  |---|---|---|---|
  | Commit | `CommitDlg` | Extension, Status, Lines added, Lines removed | all |
  | Add | `AddDlg` | Extension | Extension, Last Modified, Size |
  | Revert | `RevertDlg` | Extension, Status, Lines added, Lines removed | all |
  | Resolve | `ResolveDlg` | Extension | all |
  | Working Tree | `ChangedDlg` | Extension, Status, Lines added, Lines removed, Last Modified | all |
  | Log | `LogDlg` | Extension, Status, Lines added, Lines removed | the same four |
  | Sync, incoming | `InSyncDlg` | Extension, Status, Lines added, Lines removed | the same four |
  | Sync, outgoing | `OutSyncDlg` | Extension, Status, Lines added, Lines removed | the same four |

  "All" means all nine columns, with LFS Lock Owner only when the repository uses LFS.
- **Last Modified**: `CLoglistUtils::FormatDateAndTime(..., DATE_SHORTDATE, true, relativeTimes)`, with `RelativeTimes` (default off). It is empty for entries with the `DELETED` flag (a missing file has it too).
- **Size**: `StrFormatByteSize64`. It is empty for directories.
- **LFS Lock Owner**: `git lfs locks --json`, reading `path` and `owner.name`. It runs only when the column is visible and the repository uses LFS. Showing the column reloads the list. A failure shows "Failed to get LFS locks file list" followed by git's error output.
- **Show ignore local changes flagged files** (`ChangedDlg`): off by default and not saved. It lists the index entries that have assume-valid or skip-worktree set (`FillBasedOnIndexFlags`). Skip-worktree wins when both flags are set.
- **Merged**: `CTGitPathList::ParserFromLog` sets `LOGACTIONS_MERGED` on a path that appears in a combined-diff record (`::`), that is, a path of a merge commit that differs from every parent.
- **Statistics line** (`GetStatisticsString`, `IDS_STATUSLIST_STATUSLINE2`): `line: %d(+) %d(-) files: %s = %ld\n%s = %ld\n%s = %ld\n%s = %ld\n%s = %ld\n%s = %ld`, filled with normal, non-versioned, modified, added, deleted and conflicted. `CChangedDlg::UpdateStatistics` replaces `" = "` with `"="` and `"\n"` with `", "` and shows the result in its info label. The "normal" count is never increased, so it is always 0.
- **Changed Files** (`CFileDiffDlg::OnHdnItemclickFilelist`, `SortCompare`): columns File, Extension, Action, lines added, lines removed. Action compares the `m_Action` flag values. The line counts compare with `CSorter::A2L` ("-" is -1, empty is -2). Ties on any column except File compare the path.
- **Repository Browser** (`OnLvnColumnclickRepoList`, `CRepoListCompareFunc`): Filename compares logically (`StrCmpLogicalW`), Extension without case, Size by bytes. After the direction is applied, folders stay above files in both directions. The sort stays when the user opens another folder.
- **Worktree List** (`OnLvnColumnclickWorktreeList`): each column compares, and a tie falls through to the next columns in the order Path, SHA-1, Branch, Locked, Reason. `Refresh()` clears the sort.

Upstream's `CSorter::operator()` for the status list could not be read (its file is not where the header suggests). The comparisons in "Sorting the status list" below are therefore KoopaGit's, modelled on `CSorter::A2L` and on the other upstream sorters above.

## Design

### 1. Statuses (`crates/koopagit-core/src/status.rs`)

`Action` gets three variants:

| Variant | `name()` | `wc_status()` | Menu flags (`filelist_menu::status_flags`) | Colour class |
|---|---|---|---|---|
| `Merged` | `Merged` | `Modified` | `MODIFIED \| MERGED` (new `st::MERGED = 0x80`) | 1 (green, the Added colour) |
| `AssumeValid` | `Assume valid/unchanged` | `Normal` | `ASSUMEVALID` | 0 |
| `SkipWorktree` | `Skip worktree` | `Normal` | `SKIPWORKTREE` | 0 |

Every `match` on `Action` handles the new variants. Outside the table above, `Merged` behaves as `Modified` (check links, colour, counts), and the two flag variants behave as an unchanged tracked file. `CheckLink::Modified` includes `Merged`. `CheckLink::Versioned` includes the two flag variants.

**Index-flagged files.** A new `Repo::index_flagged(&self, pathspecs: &[String]) -> Result<Vec<StatusEntry>>` reads the index with `gix`, as `path_states` does today. It returns one entry per file whose index entry has `SKIP_WORKTREE` or `ASSUME_VALID`, sorted by path. The entry has `staged: None` and `unstaged: Some(Action::SkipWorktree)` when skip-worktree is set, else `Some(Action::AssumeValid)`. `pathspecs` limits the result as in `status` (folders match recursively; empty means all).

**Merged files.** A new `Repo::merged_paths(&self, commit: &str) -> Result<HashSet<String>>` returns the paths that differ between the commit and each of its parents. It runs one `gix` tree diff per parent, as `pair_changes` does, and keeps the paths found in every diff. A commit with fewer than two parents returns an empty set.

**LFS locks.** A new `Repo::lfs_lock_owners(&self) -> Result<HashMap<String, String>>` runs `git lfs locks --json` through the existing git CLI wrapper. It maps each `path` to `owner.name` and skips records without an `id`. Parsing is a separate pure function, `parse_lfs_locks(json: &str)`. `serde_json` becomes a direct dependency of `koopagit-core`. It is already in `Cargo.lock`.

### 2. Column model (`crates/koopagit-dialogs/src/filelist_columns.rs`, new, pure)

- `Column`: Path 0, Filename 1, Extension 2, Status 3, Lines added 4, Lines removed 5, Last Modified 6, Size 7, LFS Lock Owner 8. The numbers are upstream's column indexes and bit positions. The captions are §3.1's labels. A dialog can rename the Path and Status captions, as `FileList` allows today ("File" and "Action" in Changed Files).
- `ColumnConfig { key: Option<&'static str>, default: u32, allowed: u32 }`: one constant per dialog, with the values of the upstream table above. `key: None` means the list has no column chooser and saves nothing (Changed Files).
- `ColumnLayout`: the visible mask and the width of each column.
  - `ColumnLayout::load(settings, config, uses_lfs)` reads `StatusColumns\<key>Version`. When it is 7, it reads `StatusColumns\<key>` and `StatusColumns\<key>_Width`. Otherwise it uses the defaults. The visible mask is always limited to the allowed mask, Path is always visible, and LFS Lock Owner is allowed only when `uses_lfs` is true. A width string that is not 9×8 hex digits is ignored as a whole. `7FFFFFFF` means the default width.
  - `ColumnLayout::save(settings)` writes those three keys. It writes no `_Order` key, because KoopaGit does not reorder columns (see Decision 4).
  - Default widths in logical pixels: Filename 140, Extension 70, Status 90, Lines added 80, Lines removed 90, Last Modified 120, Size 80, LFS Lock Owner 120. Path has no stored width: it fills the space the other columns leave, and is at least 120 px wide.
  - `toggle(column)`, `reset()` and `set_width(column, px)`. A width is kept between 30 and 1000 px. `reset()` returns to the default mask and widths.
- `SortKey { column: Column, ascending: bool }` and `fn click(current: Option<SortKey>, column) -> SortKey`: the same column flips `ascending`, and another column gives `ascending: true`.

### 3. Cell data (`crates/koopagit-dialogs/src/filelist.rs`)

- `Item` gets `meta: FileMeta`, with `FileMeta { mtime: Option<i64>, size: Option<u64>, lfs_owner: Option<String> }` and `Default`. Every place that builds an `Item` sets `meta: FileMeta::default()`.
- `fn fill_meta(workdir: &Path, items: &mut [Item], want_time_size: bool, lfs: Option<&HashMap<String, String>>)`:
  - With `want_time_size`, it reads `std::fs::symlink_metadata` of each row's working-tree file. It sets `mtime` unless the row's flags include `DEL` (Deleted or Missing), and it sets `size` unless the row is a directory. A failed read leaves both empty.
  - With `lfs`, it sets `lfs_owner` from the map by path. Only rows already in the list get an owner. No row is added for a locked file that is not listed.
- `FileRow` (`common.slint`) gets `filename`, `modified`, `size` and `lfs-owner` strings. `to_row` fills them:
  - Filename is the last path component.
  - Last Modified is `format::short_datetime(mtime, offset)`, where `offset` is the local time-zone offset at that time. It comes from `jiff::Timestamp::from_second(mtime).to_zoned(jiff::tz::TimeZone::system())`. `jiff` becomes a direct dependency of `koopagit-dialogs`; it is already in `Cargo.lock` through `gix`. With the `RelativeTimes` setting on, the cell is `format::relative_time(mtime, now)` instead.
  - Size is `koopagit_core::extras::format_size(size)`.
  - LFS Lock Owner is the owner name, or empty.
- **When the data is read.** A load reads times and sizes only when Last Modified or Size is visible, and runs `lfs_lock_owners` only when LFS Lock Owner is visible. The work runs where the dialog's load runs today: on the worker for Commit and Working Tree, and on the UI thread for Add, Revert and Resolve. When `lfs_lock_owners` fails, the dialog shows a non-blocking message box: `Failed to get LFS locks file list` and a new line, followed by git's error output. It is shown once per load, and the column stays empty.
- `RowInfo.lfs_locked` becomes `Some(owner is not empty)` when the LFS Lock Owner column is visible, and stays `None` otherwise. The Lock / Unlock menu entries already use this.

### 4. Sorting the status list (`filelist_columns.rs`)

`fn sort_order(items: &[Item], numstat: &HashMap<String, (u32, u32)>, key: SortKey) -> Vec<usize>` returns the new order as old indexes. It builds one sort key per item first, then runs one stable sort, so a sort costs O(n log n) and runs no git.

The comparison per column:

- **Path, Filename, Extension, LFS Lock Owner**: `logical_cmp`, a new pure function. It compares without case, and it compares runs of digits by their number ("file2" before "file10"), as `StrCmpLogicalW` does.
- **Status**: `logical_cmp` on the status text.
- **Lines added, Lines removed**: by number. A binary file ("-") sorts as -1 and an empty cell as -2, as `CSorter::A2L` does.
- **Last Modified**: by time, with an empty cell as the oldest.
- **Size**: by bytes, with an empty cell as the smallest.

A tie on any column except Path compares the path with `logical_cmp`. A descending sort reverses the comparison, so the tie-break also reverses. A full tie keeps the load's order.

The same file gives `fn apply_order<T>(v: &mut Vec<T>, order: &[usize])` for dialogs that keep parallel vectors (the Log keeps `files` and `changes`).

### 5. The shared `FileList` (`crates/koopagit-ui/ui/common.slint`)

- A new struct `FileColumn { id: int, title: string, width: length, visible: bool, right: bool, sort: int }`. `sort` is 0 (not sorted), 1 (ascending) or 2 (descending). `right` right-aligns the cell (Lines added, Lines removed, Size).
- `FileList` gets `in-out property <[FileColumn]> columns` and `in property <bool> column-menu`. It loses `show-numstat`. The `path-header` and `status-header` properties go away too: the titles come from `columns`.
- **Header.** The header repeats over the visible columns, after the check box space when `checkable`. Path takes the remaining width (`horizontal-stretch: 1`, `min-width: 120px`). Every other column has `min-width` and `max-width` equal to its `width`. A sorted column's caption ends with " ▲" when ascending and " ▼" when descending.
- **Click.** A left click on a header cell calls `FileListBridge.header-clicked(list, id)`. Nothing happens while `busy`.
- **Resize.** Each column except Path has a 6 px handle at its right edge, with the resize cursor. Dragging it changes the model's `width` at once, kept between 30 and 1000 px. On release it calls `FileListBridge.column-resized(list, id, width)` with the width in logical pixels.
- **Column chooser.** When `column-menu` is true, a right-click on the header opens a native menu (`ContextMenuArea`). It has one checkable `MenuItem` per entry of `columns` except Path, with its title and `checked: visible`. A separator follows, then "Reset columns". Picking a column calls `FileListBridge.column-toggled(list, id)`. Picking "Reset columns" calls `FileListBridge.columns-reset(list)`.
- **Rows.** Each row repeats over the same visible columns with the same widths. The cell text comes from a pure function in the component that maps the column id to the `FileRow` field. Path keeps its colour by `kind`, and the other cells keep today's colours (Extension muted in the modern theme, the line counts in `Theme.plus` and `Theme.minus`).
- **No horizontal scrolling.** When the columns are wider than the list, Path shrinks to 120 px, and the columns past the right edge are cut off (see Decision 4).

### 6. `FileListMenu` (`crates/koopagit-dialogs/src/filelist_actions.rs`)

- `FileListHost` gets two fields:
  - `columns: Rc<VecModel<FileColumn>>`. The dialog sets its `FileList.columns` to this model.
  - `resort: Box<dyn Fn()>`. It re-sorts the dialog's rows with the list's current sort and rebuilds the model, without reloading. It may reuse the dialog's normal row rebuild, which ends with `after_rebuild`. The header click below fixes the selection after `resort` returns.
- `FileListMenu` keeps a `ColumnConfig`, a `ColumnLayout` and an `Option<SortKey>`. A new method `set_columns(config, uses_lfs)` loads the layout from `Settings::load_default()` and fills the columns model. Each dialog calls it once after `new`.
- `FileListMenu::sort(&self, items: &mut Vec<Item>, numstat)` applies the current sort, or does nothing when there is none. `FileListMenu::sort_order(&self, items, numstat) -> Option<Vec<usize>>` is for dialogs with parallel vectors. Each dialog calls one of them on every load, before it builds the rows. This makes the sort survive F5, every reload after a menu action, and every check box that reloads.
- **Header click.** `header_clicked(id)` updates the sort with `click`. It remembers the selected rows' paths and the current row's path, and calls `host.resort`. It then maps the selection and the current row to their new indexes by path, calls `after_rebuild`, and updates the `sort` field of the columns model. Check marks stay on their files, because they live on the items.
- **Chooser.** `column_toggled(id)` and `columns_reset()` change the layout, save it with `Settings::load_default()` and `save()`, and update the columns model. When the change makes Last Modified, Size or LFS Lock Owner visible, they then call `host.refresh`, so the load reads the new data. A reset asks first with Yes/No through the existing non-blocking `confirm`.
- **Resize.** `column_resized(id, width)` stores the width and saves the layout.
- `FileListBridge` gets the four callbacks named in section 5, routed by list id like the others.

The menu texts "Reset columns" and its question "Do you really want to reset the columns to their default settings?" stand in for `IDS_STATUSLIST_RESETCOLUMNORDER` and `IDS_CONFIRMRESETCOLUMNORDER`. The build looks for both ids in upstream's `src/Resources/*.rc` and uses upstream's English text when it finds it.

### 7. Dialogs that use the shared list

Each dialog calls `set_columns` with its constant from the upstream table and gives `FileListHost` its `columns` model and `resort` closure:

- **Commit** (`commit.rs`): sorts on each load result before `sync(true)`. `resort` sorts `items` in place and runs the same row rebuild as `sync`.
- **Add, Revert, Resolve** (`fileops.rs`): `ListSpec.show_numstat` is replaced by a `columns: ColumnConfig`. The numstat is read when Lines added or Lines removed is visible. Add now shows Path and Extension only, and Resolve does the same, as upstream (Status leaves their default view). `sync` sorts before it builds the rows.
- **Working Tree** (`workingtree.rs`): see section 8.
- **Log** (`log.rs`): when the file list is set, it gets the sort order from `sort_order` and applies it to `st.files` and to `st.changes` with `apply_order`. `resort` does the same on the stored lists.
- **Sync** (`sync.rs`): both lists, as `InSyncDlg` and `OutSyncDlg`.
- **Changed Files** (`filediff.rs`): `key: None`, and all five of its columns (File, Extension, Action, Lines added, Lines removed) are visible, as today. It has no chooser and saves no widths. It sorts as section 9 says.

### 8. Working Tree (`workingtree.rs`, `files.slint`)

- **The check box.** `WorkingTreeDialog` gets `in-out property <bool> show-local-changes-ignored` (default false). The check box "Show ignore local changes flagged files" sits between "Show unversioned files" and "Show ignored files". It is always enabled, it has no access key, and toggling it reloads the list. Its state is not saved.
- **The load.** `WorkingTreeRequest` gets `show_local_changes_ignored`. When it is set, `load` calls `index_flagged` with the same filters as the status (none when "Show Whole Project" is on). It appends each flagged file whose path is not already in the list, after the status rows. A file that is in the status list keeps its status row.
- **The menu.** The flagged rows carry `ASSUMEVALID` or `SKIPWORKTREE` in their menu flags. So the existing gating in `filelist_menu.rs` offers, as §3.4 says: "Skip worktree" on an assume-valid row, "Assume Unchanged" on a skip-worktree row, and "Unflag as skip-worktree and assume-unchanged" on both. "Commit..." is not offered on them. No menu code changes for this.
- **The statistics line.** `summary()` is replaced by `filelist::statistics_line(items, numstat) -> String`:
  `line: <added>(+) <removed>(-) files: normal=0, non-versioned=<n>, modified=<n>, added=<n>, deleted=<n>, conflicted=<n>`.
  - The line totals are the sums of the numstat values of the listed rows.
  - non-versioned counts Unversioned and Ignored. modified counts Modified, Renamed and Merged. added counts Added and Copied. deleted counts Deleted and Missing. conflicted counts Unmerged.
  - Flagged-only rows are counted in none of them. "normal" is always 0, as upstream.
- **Default columns.** Last Modified is visible by default (`ChangedDlg`), so the Working Tree load reads times and sizes unless the user hides the column.

### 9. Sorting in the other lists

- **Merged in the Log.** When the Log's file list shows one commit with two or more parents, the worker also calls `merged_paths(commit)`. A file whose first-parent action is Modified, Renamed or Copied, and that is in the set, gets `Action::Merged`. Added and Deleted files keep their text, because §3.2 puts them before Merged. The worker does nothing extra for other selections.
- **Changed Files** (`filediff.rs`): a header click sorts `st.files` with a pure `sort_changed(files, key)`. File compares the shown path text. Extension compares without case. Action compares `status_flags(action)`. The line counts compare as `A2L` does ("-" is -1, empty is -2). A tie on any column except File compares the path. The sort is applied again after each filter change and each reload.
- **Repository Browser** (`repobrowser.rs`, `repobrowser.slint`): the dialog gets `sort-column` (-1 for none) and `sort-ascending` properties and a `sort-clicked(int)` callback. Each header cell gets a click area and the " ▲" or " ▼" suffix. A pure `sort_entries(entries, key)` compares: Filename with `logical_cmp`, Extension without case, Size by bytes (no size is smallest). A tie compares the name with `logical_cmp`. The direction is applied, and then folders and submodules stay above files in both directions. The sort stays for the window's life, and applies to each folder the user opens. Before the first click, the order is today's.
- **Worktree List** (`worktree.rs`, `worktree.slint`): the same properties, callback and header click. A pure `sort_worktrees(rows, key)` compares the clicked column first and then the remaining columns in the order Path, SHA-1, Branch, Locked, Reason, as upstream's fall-through does. Path, Branch and Reason use `logical_cmp`, SHA-1 compares the text, and Locked puts not-locked first. The direction reverses the whole result. A refresh clears the sort and the arrow, as upstream's `Refresh()` does.

The selection in these three lists is kept by path or name across a sort, as in section 6.

### 10. Docs

- `docs/spec/spec-dialogs.md` gets a §3.6 "Header: sorting and column chooser". It records the upstream facts above: the header click, the chooser, the saved keys, the dialog table, the Changed Files, Repository Browser and Worktree List sorters, and that the status list's own sorter was not readable.
- `docs/divergences.md`, "File list context menu" table: the "Column-specific copy" row's reason becomes "Not offered yet. The header now knows each column's position, but this item did not add the entry."
- `docs/divergences.md` gets a new row in the same table, "File list header": TortoiseGit lets the user drag columns into a new order and scrolls the list sideways. KoopaGit keeps the upstream column order, Path fills the width the other columns leave, and the columns past the right edge are cut off. The reason: the list is drawn by hand in Slint, and a list that scrolls sideways needs its header to scroll with it.

### Tests

All in the existing `#[cfg(test)]` modules or new ones beside the code:

- `status.rs`: `name()` for the three new variants. `index_flagged` on a temp repository with one `--assume-unchanged` file, one `--skip-worktree` file and one file with both (it gives Skip worktree), limited by a pathspec. `merged_paths` on a temp repository with a merge where one file changed on both sides and one on one side only.
- `parse_lfs_locks`: a sample `git lfs locks --json` output, including a record without an `id`.
- `filelist_columns.rs`:
  - Load and save round-trip through `Settings`, with the exact key names and the `%08X` width format.
  - A version other than 7 gives the defaults. A malformed width string gives default widths.
  - The allowed mask limits the visible mask. LFS is dropped without `uses_lfs`. Path cannot be hidden.
  - `click`: a new column is ascending, and the same column flips.
  - `sort_order` per column, with ties broken by path, empty cells last in ascending order, binary "-" above empty, and a stable result for full ties.
  - `logical_cmp`: "file2" before "file10", and case does not matter.
- `filelist.rs`: `fill_meta` gives no time for a missing file and no size for a folder. `to_row` fills the four new fields. `statistics_line` for a list with every kind of row, with flagged rows counted nowhere.
- `filelist_actions.rs`: a header click keeps the same files selected and the same current file, and a second click reverses the order. A reload after a sort keeps the sort.
- `workingtree.rs`: `load` with `show_local_changes_ignored` lists the flagged file once, and a flagged file that also has a status keeps its status row.
- `filediff.rs`, `repobrowser.rs`, `worktree.rs`: the pure sort functions, including folders above files in both directions in the Repository Browser, and the fall-through order in the Worktree List.
- `tests/keyboard_lists.rs` keeps passing with the new `FileList` properties.

## To-dos

None.

## Decisions

### Decision 1: How does a sort reach the rows, given that the menu, the selection and the check marks all use row indexes?

- **Sort the dialog's items in place.** Each dialog sorts its own item list before it builds the rows. Every index keeps meaning "this row is this item", and only the selection needs a remap on a header click.
- **Keep the items in load order, and map view rows to items.** Every place that turns a row index into an item must go through the map: the menu, Enter, Space, check boxes and the Log's diff pane.

**Recommended:** sort the dialog's items in place.
**Chosen:** sort the dialog's items in place.
**Why:** the code already assumes row *i* is item *i* in many places. In-place sorting touches one load path per dialog, and the check marks move with their items for free.

### Decision 2: When are times, sizes and LFS lock owners read?

- **Only when their column is visible, in the dialog's load.** Showing one of these columns reloads the list.
- **Always.** Every load stats every file, and runs `git lfs locks` when the repository uses LFS.
- **Lazily, for the rows on screen.** Needs a custom Slint model in place of `VecModel`.

**Recommended:** only when their column is visible.
**Chosen:** only when their column is visible.
**Why:** it is what upstream does for LFS locks, and it keeps the load cost of #42 when the columns are hidden. `git lfs locks` talks to the server, so it must never run unasked.

### Decision 3: Which columns does each dialog show and allow?

- **Upstream's `Init` arguments** (the table above). Add and Resolve lose their Status column by default, and the Log and Sync lists allow only their four default columns.
- **Today's columns as the defaults, and all columns allowed everywhere.**

**Recommended:** upstream's `Init` arguments.
**Chosen:** upstream's `Init` arguments.
**Why:** TortoiseGit is the spec. A time or size on a list of committed files would show the working-tree file, which is misleading, and upstream does not offer it there.

### Decision 4: How far does the header go: resizing, reordering and horizontal scrolling?

- **Resize and choose columns. No reordering. No horizontal scrolling: Path fills the remaining width.** Recorded in `docs/divergences.md`.
- **Also drag columns into a new order and scroll sideways.** Needs a header that scrolls with the rows and a drag-and-drop for header cells.

**Recommended:** resize and choose only.
**Chosen:** resize and choose only.
**Why:** the issue asks for chosen columns and widths. Reordering and sideways scrolling need much more hand-drawn widget code for little gain.

### Decision 5: How does the status list compare cells when sorting?

- **Logical text compare, numbers by value, `A2L` for line counts, empty cells lowest, ties by path.**
- **Plain text compare of the shown cell for every column.** Dates and sizes would sort wrong ("9 KB" after "10 KB").

**Recommended:** logical compare, values by value.
**Chosen:** logical compare, values by value.
**Why:** upstream's own sorter could not be read, but its `A2L` helper and `s_bSortLogical` default show it compares values and uses logical text order, as its other lists do.

### Decision 6: Is the sort saved?

- **No. It lives on the list for the window's life.** It survives reloads, as upstream.
- **Yes, per dialog in the settings.**

**Recommended:** no.
**Chosen:** no.
**Why:** upstream keeps the sort only on the control. The issue asks only that it survive a refresh.

### Decision 7: Where does "Merged" appear?

- **In the Log, for files of a single merge commit that differ from every parent.** This is upstream's combined-diff rule.
- **Nowhere.** The variant exists but no list produces it.

**Recommended:** in the Log for merge commits.
**Chosen:** in the Log for merge commits.
**Why:** the issue asks for the text to be produced. One extra tree diff per other parent, only for a single selected merge commit, is cheap.

### Decision 8: Where is the statistics line shown?

- **In Working Tree's summary line only, replacing today's summary**, as `CChangedDlg::UpdateStatistics` does.
- **Also as a tooltip on the "files selected" label of Commit, Add and Revert.**

**Recommended:** Working Tree only.
**Chosen:** Working Tree only.
**Why:** that is the one place upstream was confirmed to show it. A tooltip elsewhere would be a guess.

### Decision 9: Is "Column-specific copy" added now that the header knows each column?

- **No. Keep the divergence, with an updated reason.**
- **Yes.** The right-press position gives the column, and the copy menu gets "column '<name>'".

**Recommended:** no.
**Chosen:** no.
**Why:** the issue allows it to stay a divergence, and the item is already large. It is a small follow-up on top of this work.
