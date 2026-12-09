# Task plan: file list columns, sorting and the new statuses

**Goal:** the shared file list gets upstream's nine columns, a column chooser, header-click sorting and the Merged / Assume valid / Skip worktree statuses, and Changed Files, Repository Browser and Worktree List sort on a header click.

**Spec:** `docs/superpowers/specs/2026-12-09-file-lists-last-modified-size-and-lfs-lo-design.md`

## Drift

- `FileListMenu::row_info` already reads the index flags of each working-tree row with `Repo::index_flags`. Flagged rows from the new check box therefore get `ASSUMEVALID` / `SKIPWORKTREE` both from `status_flags` and from that lookup. No menu change is needed, as spec §8 says.
- Add, Revert and Resolve read the numstat once when the dialog opens. With the column chooser, Lines added / Lines removed can become visible later, so `pick_files` keeps the numstat in a cell and reads it on the reload that a chooser change starts.
- Slint cannot leave Path out of a `for` over `columns`, so `FileList` gets a second model, `chooser` (every allowed column but Path), filled by `FileListMenu` and set by each dialog with `chooser_model()`. The chooser menu sits outside the list's layout as a zero-size `ContextMenuArea`; wrapping the header in it broke the Log's divider drag.
- `IDS_STATUSLIST_RESETCOLUMNORDER` and `IDS_CONFIRMRESETCOLUMNORDER` are not in upstream's `TortoiseProcENG.rc`, so the spec's stand-in texts are used and recorded in `docs/divergences.md`.
- Spec §4 sorts a binary file's "-" as -1. The core line counts (`parse_numstat_z`) store a binary file as 0 added, 0 removed, and the status lists show "0", so the sort reads it as 0. In the Log, a binary file of a commit has no line count and sorts as an empty cell. Telling binary files apart needs a change to the shared line-count data of every list, so it waits for a follow-up.
- The Log sent line counts and diffs back by load-order row, which a header sort breaks. They now carry the file's path, and the counts are stored with the list so a re-sort keeps them and can sort by them.
- `format::short_datetime(time, offset)` takes the offset in seconds. The spec's jiff offset is passed in seconds.

## Global constraints

- Column numbers and bits: Path 0, Filename 1, Extension 2, Status 3, Lines added 4, Lines removed 5, Last Modified 6, Size 7, LFS Lock Owner 8.
- Settings keys: `StatusColumns\<key>`, `StatusColumns\<key>_Width` (9 × `%08X`, `7FFFFFFF` = default), `StatusColumns\<key>Version` = 7. No `_Order` key.
- Containers: `CommitDlg`, `AddDlg`, `RevertDlg`, `ResolveDlg`, `ChangedDlg`, `LogDlg`, `InSyncDlg`, `OutSyncDlg`; Changed Files has no key.
- Default widths: Filename 140, Extension 70, Status 90, Lines added 80, Lines removed 90, Last Modified 120, Size 80, LFS Lock Owner 120. Path min 120 px and fills the rest. Widths kept between 30 and 1000 px.
- Sorted caption suffix: " ▲" ascending, " ▼" descending. New column starts ascending; same column flips.
- Status texts: "Merged", "Assume valid/unchanged", "Skip worktree". `st::MERGED = 0x80`.
- Check box text: "Show ignore local changes flagged files", between "Show unversioned files" and "Show ignored files", not saved.
- Statistics line: `line: <a>(+) <r>(-) files: normal=0, non-versioned=<n>, modified=<n>, added=<n>, deleted=<n>, conflicted=<n>`.
- LFS failure text: `Failed to get LFS locks file list` + new line + git's error output, once per load.
- Times, sizes and LFS owners are read only when their column is visible; `git lfs locks` never runs otherwise.
- The sort is never saved.

## File list

- `crates/koopagit-core/src/status.rs`: the three `Action` variants, `index_flagged`, `merged_paths`.
- `crates/koopagit-core/src/lfs.rs` (new): `parse_lfs_locks` and `Repo::lfs_lock_owners`.
- `crates/koopagit-core/Cargo.toml`: `serde_json` direct dependency.
- `crates/koopagit-dialogs/Cargo.toml`: `jiff` direct dependency.
- `crates/koopagit-dialogs/src/filelist_columns.rs` (new): column model, layout load/save, sort key, `logical_cmp`, `sort_order`, `apply_order`.
- `crates/koopagit-dialogs/src/filelist.rs`: `FileMeta`, `fill_meta`, new `to_row` fields, `statistics_line`.
- `crates/koopagit-dialogs/src/filelist_menu.rs`: `st::MERGED` and `status_flags` for the new variants.
- `crates/koopagit-dialogs/src/filelist_actions.rs`: `FileListHost.columns` / `resort`, column state, header click, chooser, resize, bridge routing.
- `crates/koopagit-ui/ui/common.slint`: `FileRow` fields, `FileColumn`, the new header and rows of `FileList`, the four bridge callbacks.
- `crates/koopagit-ui/ui/{commit,files,log,sync,filediff}.slint`: pass `columns` / `column-menu` instead of `show-numstat` and header captions; Working Tree check box.
- `crates/koopagit-dialogs/src/{commit,fileops,workingtree,log,sync,filediff}.rs`: wire columns, sort on load, meta reads.
- `crates/koopagit-dialogs/src/{repobrowser,worktree}.rs`, `crates/koopagit-ui/ui/{repobrowser,worktree}.slint`: header sort.
- `crates/koopagit-dialogs/tests/keyboard_lists.rs`: new `FileListHost` fields.
- `docs/spec/spec-dialogs.md` §3.6, `docs/divergences.md`: upstream facts and the header divergence.

## Tasks

### Task 1: the new statuses in the core

Deliverable: `Action::Merged`, `Action::AssumeValid`, `Action::SkipWorktree` with their names, `wc_status`, menu flags and colours, plus `Repo::index_flagged`, `Repo::merged_paths`, `Repo::lfs_lock_owners` and `parse_lfs_locks`. Spec §1 and the §1 table; the Merged and flag-variant behaviour in `CheckLink`, `kind`, `status_flags` and every other `match` on `Action`.
Files: `status.rs`, new `lfs.rs`, `lib.rs`, core `Cargo.toml`, `filelist.rs`, `filelist_menu.rs`, `filediff.rs`, `fileops.rs` (dialogs), core `fileops.rs` / `commit.rs` where they match.
Produces: `index_flagged(&self, pathspecs: &[String]) -> Result<Vec<StatusEntry>>`, `merged_paths(&self, commit: &str) -> Result<HashSet<String>>`, `lfs_lock_owners(&self) -> Result<HashMap<String, String>>`, `parse_lfs_locks(json: &str) -> Result<HashMap<String, String>>`.

### Task 2: the column model and the sort logic

Deliverable: the pure `filelist_columns.rs` (`Column`, `ColumnConfig` constants for every dialog, `ColumnLayout` with `load`, `save`, `toggle`, `reset`, `set_width`, `SortKey`, `click`, `logical_cmp`, `sort_order`, `apply_order`), and in `filelist.rs` the `FileMeta` on `Item`, `fill_meta`, the four new `FileRow` fields filled by `to_row`, and `statistics_line`. Spec §2, §3 (data parts), §4, §8 statistics line.
Files: `filelist_columns.rs`, `filelist.rs`, `lib.rs`, `common.slint` (`FileRow` fields only), dialogs `Cargo.toml`, every `Item { .. }` builder.
Produces: `ColumnLayout::visible(Column) -> bool`, `ColumnLayout::width(Column) -> u32`, `to_row(item, numstat, relative_now: Option<i64>)` style options in a small `RowOptions` (relative times), `fill_meta(workdir, items, want_time_size, lfs)`.

### Task 3: the shared list header and every status list

Deliverable: the new `FileList` header (columns from a model, sort arrows, click, resize handles, chooser menu), `FileListMenu` column state, header click, chooser and resize, and Commit, Add, Revert, Resolve, Working Tree, Log and Sync wired with their containers, sort on each load, and meta / LFS reads when visible. The docs §3.6 and the divergence rows. Spec §5, §6, §7, §3 "when the data is read", §10.
Files: `common.slint`, `commit.slint`, `files.slint`, `log.slint`, `sync.slint`, `filediff.slint` (captions only), `filelist_actions.rs`, `commit.rs`, `fileops.rs`, `workingtree.rs`, `log.rs`, `sync.rs`, `filediff.rs`, `keyboard_lists.rs`, the two docs.
Produces: `FileListHost { columns, resort }`, `FileListMenu::set_columns(config, uses_lfs)`, `sort`, `sort_order`, `wants_time_size()`, `wants_lfs()`, `wants_numstat()`, `header_clicked`, `column_toggled`, `columns_reset`, `column_resized`.

### Task 4: Working Tree flagged files and statistics line

Deliverable: the "Show ignore local changes flagged files" check box, the flagged rows appended by `load`, and `statistics_line` as the summary. Spec §8.
Files: `files.slint`, `workingtree.rs`.

### Task 5: Merged in the Log

Deliverable: a single selected merge commit marks its files that differ from every parent as Merged. Spec §9 first bullet, Decision 7.
Files: `log.rs`.

### Task 6: Changed Files sorting

Deliverable: header click sorts Changed Files with the pure `sort_changed`, kept across filter changes and reloads, with the selection kept by path. Spec §9 Changed Files.
Files: `filediff.rs`, `filediff.slint` if needed.

### Task 7: Repository Browser and Worktree List sorting

Deliverable: `sort-column` / `sort-ascending` / `sort-clicked` on both dialogs, pure `sort_entries` (folders first both ways) and `sort_worktrees` (fall-through order, cleared on refresh), selection kept by name or path. Spec §9.
Files: `repobrowser.rs`, `repobrowser.slint`, `worktree.rs`, `worktree.slint`.

## Spec coverage

§1: Task 1. §2, §4: Task 2. §3: Task 2 (data) and Task 3 (when read, LFS failure, `lfs_locked`). §5, §6, §7: Task 3. §8: Task 4 (statistics function from Task 2). §9: Tasks 5, 6, 7. §10: Task 3. Tests: beside each task.
