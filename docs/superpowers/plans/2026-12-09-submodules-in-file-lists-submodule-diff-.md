# Submodules in file lists, Three way diff, one unified diff: task plan

**Goal**: the file status list's actions, `/command:diff` and `/command:revert` handle submodules, merge rows, several-file unified diffs, missing files and LFS locks as TortoiseGit does.

**Spec**: `docs/superpowers/specs/2026-12-09-submodules-in-file-lists-submodule-diff--design.md`

## Drift

- The Log does not load a commit's files with `Repo::commit_changes`. Its worker (`LogWorker::work` in `log.rs`) calls `Repo::pair_changes` (gix). The merge-combined lookup (spec 1.1) runs in that worker, for a single picked commit that has two or more parents. It needs the parent count, which `Picked` lacks; the worker asks git (`rev-parse --verify -q <id>^2`).
- The Log builds its file list `Item`s with `is_dir: false`, so "Show log of submodule" never shows there, and Compare on a submodule row in the Log would not reach the submodule diff. The build sets `is_dir` from `ChangedFile::is_submodule` in the Log's rows, so spec 1.3 and 1.5 are reachable from the Log.
- `koopagit-merge`'s internal three-way window (`viewers::run_conflict`) reads only the merged file and its markers. The three-way diff of spec 1.3 opens it on the merged blob as the spec says. What it shows is that window's existing behaviour.

## Global constraints

- Names and copy are TortoiseGit's, verbatim as the spec writes them: `Three way diff`, `Compare with base`, `Submodule Diff`, `To (Working Tree)`, `Handle submodules`, `Select file`, `No differences found!`, the revert and missing-file messages.
- `PARENT_MASK = 0x00FF_FFFF`, `MERGE_MASK = 0x0100_0000`.
- Parent revision is `<rev>^<(parent_no & PARENT_MASK) + 1>`.
- `LogSubmoduleShowRevision` is a DWORD setting, default 1.
- Every git command passes `--end-of-options` before revisions; diff commands pass `--no-color`.
- `serde_json` is added to `koopagit-core` at 1.0.154; no new crate in `Cargo.lock`.
- Launcher command names and options stay TortoiseGit's; no KoopaGit-only switch except `/title:` on `koopagit-merge` (spec 1.4).
- Submodule Diff colours: `#D3F99A`, `#F9C7E5`, `#B0DFF4`, `#F4CF9F`, `#DEDEDE`; not-ok subject `#FF0000` on white text; dirty hash `#FFFF00` with red text.
- Tests that clone a submodule over `file://` pass `-c protocol.file.allow=always`.

## File list

- `crates/koopagit-dialogs/src/filelist_menu.rs`: masks, `RowInfo::parent_no`, "Three way diff" label, builder tests.
- `crates/koopagit-dialogs/src/filelist.rs`: `Item::parent_no`.
- `crates/koopagit-dialogs/src/filelist_actions.rs`: `compare_step`, `log_invocation`, unified diff text, LFS load, parent revisions, Revert through the new builder.
- `crates/koopagit-dialogs/src/log.rs`: merge rows, `is_dir` for submodules, displayed range.
- `crates/koopagit-dialogs/src/diffcmd.rs`: `start_merge`, missing-file question, submodule routing.
- `crates/koopagit-dialogs/src/filediff.rs`: "Show log of submodule" at `rev2`.
- `crates/koopagit-dialogs/src/subdiff.rs` (new) and `crates/koopagit-ui/ui/subdiff.slint` (new): the Submodule Diff window.
- `crates/koopagit-dialogs/src/misc.rs`: `subupdate` honours `/selectedpath`.
- `crates/koopagit-dialogs/src/progress.rs`: `PostAction::more`.
- `crates/koopagit-dialogs/src/fileops.rs`: Revert dialog uses the new builder, "Handle submodules", the unversioned note.
- `crates/koopagit-merge` entry (`diffcmd::merge_app`): `/title:`.
- `crates/koopagit-core/src/history.rs`: `merge_combined_paths`, `lfs_locked_paths`, `parse_lfs_locks`, `submodule_commit`.
- `crates/koopagit-core/src/subdiff.rs` (new): submodule diff reading and classification.
- `crates/koopagit-core/src/fileops.rs`: `RevertTarget`, `RevertPlan`, new `revert`.
- `crates/koopagit-core/Cargo.toml`: `serde_json`.
- `docs/divergences.md`: the two rows of spec 1.9.
- Every other place that builds an `Item`: `parent_no: 0`.

## Tasks

### Task 1: parent numbers and the "Three way diff" entry

Deliverable: rows carry a parent number, merge rows in the Log show "Three way diff", and the parent entries use the row's parent. Spec 1.1, 1.2, 1.9 (merge row). Files: `filelist_menu.rs`, `filelist.rs`, `filelist_actions.rs` (row_info, list_info, CompareParentWc, RevertToParent), `log.rs`, `history.rs`, all `Item` builders, `docs/divergences.md`. Produces `PARENT_MASK`, `MERGE_MASK`, `RowInfo::parent_no: u32`, `Item::parent_no: u32`, `Repo::merge_combined_paths(&str) -> Result<HashSet<String>>`, and a helper `parent_rev(cv, parent_no) -> String`.

### Task 2: Compare row by row

Deliverable: Compare decides per row between a launch, a diff against an empty file and a three-way merge view. Spec 1.3. Files: `filelist_actions.rs`, `diffcmd.rs`. Produces `CompareStep`, `NullSide`, `CompareEnv`, `compare_step(&RowInfo, &CompareEnv) -> CompareStep`, and `diffcmd::start_merge(settings, base, theirs, mine, merged, names, alternative, extra switches)`, which `conflicteditor` now calls.

### Task 3: one unified diff for several rows

Deliverable: "Show changes as unified diff" builds one text on a worker thread and opens one `koopagit-merge /diff:<file> /title:<title>` window. Spec 1.4. Files: `filelist_actions.rs`, `diffcmd.rs` (`merge_app` reads `/title:`). Produces a pure `unified_command(row, env) -> Vec<String>`.

### Task 4: log entries and `/range:`

Deliverable: Show log, Show log before rename/copy and Show log of submodule build TortoiseGit's command lines, with the displayed range and the recorded submodule commit. Spec 1.5. Files: `filelist_actions.rs`, `log.rs`, `filediff.rs`, `history.rs`. Produces `FileListEnv::displayed_range`, `FileListMenu::set_displayed_range`, `log_invocation(action, row, env, submodule_rev) -> Invocation`, `Repo::submodule_commit(rev, path) -> Result<String>`.

### Task 5: a missing file in `/command:diff`

Deliverable: a missing working tree side asks TortoiseGit's question and lets the person pick another file. Spec 1.6. Files: `diffcmd.rs`. Produces a pure `wt_side_missing(path) -> bool` decision used by both branches, and `missing_file_text(full) -> String`.

### Task 6: LFS lock state

Deliverable: LFS Lock and LFS Unlock follow `git lfs locks --json`, loaded in the background on each refresh. Spec 1.7, 1.9 (LFS row). Files: `koopagit-core/Cargo.toml`, `history.rs`, `filelist_actions.rs`, `filelist_menu.rs` tests, `docs/divergences.md`. Produces `parse_lfs_locks(&str) -> Result<HashSet<String>>`, `Repo::lfs_locked_paths()`.

### Task 7: reading a submodule's two commits

Deliverable: `koopagit_core::subdiff` reads the from/to commits, subjects, dirty state and change type. Spec 2.2, 2.4 (core tests). Files: `crates/koopagit-core/src/subdiff.rs`, `lib.rs`. Produces `ChangeType`, `SubmoduleSide`, `SubmoduleDiff`, `SubmoduleDiffError`, `submodule_diff(repo, rel, start, end)`, pure parsers and `classify(...)`.

### Task 8: the Submodule Diff window and its routing

Deliverable: `/command:diff /submodule` and gitlink paths open the Submodule Diff window with its buttons; `subupdate` honours `/selectedpath`. Spec 2.1, 2.3, 2.4 (routing test). Files: `diffcmd.rs`, `crates/koopagit-dialogs/src/subdiff.rs`, `crates/koopagit-ui/ui/subdiff.slint`, `dialogs.slint`, `misc.rs`, `lib.rs`. Produces a pure `diff_route(...) -> DiffRoute`.

### Task 9: Revert's submodule handling

Deliverable: the new revert builder with renamed submodules, the folder error, `rev`, and the "Handle submodules" post button, used by the Revert dialog and the file list. Spec 3.1, 3.2, 3.4. Files: `koopagit-core/src/fileops.rs`, `progress.rs`, `fileops.rs` (dialogs), `filelist_actions.rs`. Produces `RevertTarget`, `RevertPlan`, `revert(rev, targets) -> Result<RevertPlan, String>`, `PostAction::more`.

### Task 10: the Revert dialog's unversioned note

Deliverable: the Revert dialog shows "Note: the folder contains unversioned items" when `UnversionedAsModified` is on and an unversioned file lies under the selection, checked on each refresh. Spec 3.3. Files: `crates/koopagit-dialogs/src/fileops.rs`. Produces a pure `unversioned_note(setting, entries, filters) -> String`.

## Spec coverage

1.1 and 1.2: Task 1. 1.3: Task 2. 1.4: Task 3. 1.5: Task 4. 1.6: Task 5. 1.7: Task 6. 1.8: each task's tests. 1.9: Tasks 1 and 6. 2.1 and 2.3: Task 8. 2.2: Task 7. 2.4: Tasks 7 and 8. 3.1, 3.2, 3.4: Task 9. 3.3: Task 10. To-dos: none.
