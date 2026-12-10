# Task plan: external diff and merge tools (#94)

**Goal:** the conflict editor waits for an external merge tool, removes its stage files and applies `MergeBlockTrustBehavior`; it asks upstream's delete/modify question; every unified-diff action honours `DiffViewer`; File Diff passes Shift as the alternative-tool switch.

**Spec:** `docs/superpowers/specs/2026-12-10-external-diff-and-merge-tools-wait-for-t-design.md`

## Drift

- The spec says the Log's changed-files list "does not use `FileList`". It does (`log.slint`, `files := FileList`). The spec's outcome stands: the Log's call to `do_diff` passes `false`, and its `activated` handler takes the new Shift argument and ignores it, like every other `FileList` user.
- Enter in a `FileList` reaches Rust through `FileListBridge.activate`, which routes to a `FileListHandler::activate`. The spec asks that `FileListBridge.activate` gets the Shift `bool`; so the trait method gets it as well, and every implementation takes it. Only the File Diff handler uses it.
- The file-list "Resolve" actions run their git commands through `FileListMenu::progress`, which has no success hook. A variant that runs a closure after a successful job is added for the cleanup.
- `koopagit_core::process::reap` drops the child when its thread cannot start. In that case the conflict editor cannot wait, so it leaves the stage files and the conflict as they are (removing the files under a running tool would break it, and asking whether the merge worked makes no sense while the tool still runs).

## Global constraints

- Window and message-box titles read "KoopaGit".
- Error texts: "Could not start external merge program!\n\n<program>\n\n<error>" and "Could not start diff viewer!\n\n<program>\n\n<error>".
- The question after the merge: "Was the merge of\n<rel>\nsuccessful?" with buttons "&Resolved" and "&No"; "&No" is the default.
- The delete/modify box: "Delete/modify merge conflict\n<rel>\n\nMine: <state>\nTheirs: <state>", buttons "Modified" (or "Created" without a base stage), "Delete", "Abort". "Abort" is the default and the cancel button; closing the box counts as "Abort".
- `after_merge`: 2 with exit OK gives Resolve, 1 gives Ask, anything else gives Leave. A signal or a failed wait is not OK.
- Stage file names: `<merged>.<KIND><ext>` with KIND in BASE, LOCAL, REMOTE.
- `DiffViewer` is a KoopaGit setting; callers without a `Settings` use `Settings::load_default()`.
- Merge tool `/deletebasetheirsmineonclose` flow for the built-in tool does not change.
- Every change ends with `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` passing.

## File list

- `crates/koopagit-core/src/tools.rs`: the pure functions (temp paths, stage parsing, after-exit decision, side states, unified viewer pick and expansion) and their tests.
- `crates/koopagit-dialogs/src/diffcmd.rs`: the conflict editor flows, the two unified-viewer starters, and the `/unified` callers.
- `crates/koopagit-dialogs/src/fileops.rs`: `/command:resolve` cleanup also removes the `merge_temp_path` files.
- `crates/koopagit-dialogs/src/filelist_actions.rs`: Resolve actions clean up after success; the handler trait's `activate` takes Shift.
- `crates/koopagit-dialogs/src/logactions.rs`, `applypatch.rs`, `sendmail.rs`: patch previews go through `start_unified_file`.
- `crates/koopagit-dialogs/src/filediff.rs`: `do_diff` takes `alternative`; the list passes Shift.
- `crates/koopagit-dialogs/src/log.rs`: passes `false` to `do_diff`; its handler takes the new argument.
- `crates/koopagit-ui/ui/common.slint`: `FileList.activated(int, bool)` and `FileListBridge.activate(int, bool)`.
- `crates/koopagit-ui/ui/{filediff,files,sync,commit,log}.slint`: handlers take the new argument.
- `docs/divergences.md`: the two new rows.

## Tasks

### Task 1: the tool logic in the core

Deliverable: the pure functions of the spec's "Pure logic in `koopagit-core`", with unit tests, and `extract_stage` building its path with `merge_temp_path`.
Spec: Design, "Pure logic in `koopagit-core`"; Tests, the `koopagit-core` list.
Files: `crates/koopagit-core/src/tools.rs`.
Interfaces: `merge_temp_path(&Path, &str) -> PathBuf`; `remove_merge_temp_files(&Path)`; `ConflictStages { base, mine, theirs: bool }` with `is_delete_conflict(&self) -> bool`; `parse_conflict_stages(&str) -> ConflictStages`; `AfterMerge { Resolve, Ask, Leave }`; `after_merge(u32, bool) -> AfterMerge`; `conflict_side_state(bool, bool) -> &'static str`; `pick_udiff_viewer(&Settings, bool) -> Tool`; `expand_udiff_command(&str, &str, &str) -> Vec<String>`.

### Task 2: the conflict editor

Deliverable: `/command:conflicteditor` asks the delete/modify question for a conflict that lacks a side, and for an external tool waits for it, removes the stage files and applies `MergeBlockTrustBehavior`; the divergences are recorded.
Spec: Design, "The conflict editor"; "Divergences"; Tests, the conflict-editor items of the `koopagit-dialogs` list.
Files: `crates/koopagit-dialogs/src/diffcmd.rs`, `docs/divergences.md`.
Interfaces: `after_external_merge(repo, rel, merged_abs, block_trust, exit_ok, ask: impl FnOnce() -> bool) -> Result<i32, String>` (removes the files, decides, runs `git add -f`; `Err` is git's output, which the caller shows with `msgbox::error`); `DeleteConflictChoice { Keep, Delete, Abort }` and `resolve_delete_conflict(repo, rel, choice) -> Result<i32, String>`.

### Task 3: cleanup when a file is marked resolved

Deliverable: `/command:resolve` and the file-list "Resolve", "Resolve using theirs" and "Resolve using mine" actions remove the `merge_temp_path` files after success.
Spec: Design, "Cleanup when a file is marked resolved"; Tests, the `fileops::remove_merge_temp_files` item.
Files: `crates/koopagit-dialogs/src/fileops.rs`, `crates/koopagit-dialogs/src/filelist_actions.rs`.
Interfaces: `FileListMenu::progress_then(title, commands, post, on_success)`.

### Task 4: the unified-diff viewer

Deliverable: every unified-diff action uses the external `DiffViewer` when set, and KoopaGitUDiff otherwise.
Spec: Design, "The unified-diff viewer" (the table of callers).
Files: `crates/koopagit-dialogs/src/diffcmd.rs`, `logactions.rs`, `applypatch.rs`, `sendmail.rs`.
Interfaces: `diffcmd::start_unified_file(&Settings, &Path, &str, bool)`; `diffcmd::show_unified_text(&Settings, &str, &str, &str, bool) -> DialogResult` (the extra `&str` is the temp-file name stem); a pure `unified_file_args(&Settings, &Path, &str, bool) -> Vec<String>` that both use, with tests.

### Task 5: the alternative switch in File Diff

Deliverable: a Shift double-click or Shift+Enter on a File Diff row opens the alternative diff tool; the context menu "Compare" and the Log pass `false`.
Spec: Design, "The alternative switch in the File Diff dialog".
Files: `crates/koopagit-ui/ui/common.slint`, the five `.slint` users of `FileList`, `crates/koopagit-dialogs/src/filediff.rs`, `filelist_actions.rs`, `log.rs` and the Rust handlers of `activated`.
Interfaces: `FileList.activated(int, bool)`, `FileListBridge.activate(int, bool)`, `FileListHandler::activate(&self, shift: bool) -> bool`, `filediff::do_diff(.., alternative: bool)`.

## Spec coverage

- Goal 1 and 3, "The conflict editor", Decisions 1 to 3: Task 2 (logic in Task 1).
- Goal 2, "Cleanup when a file is marked resolved": Tasks 1, 2 and 3.
- Goal 4, "The unified-diff viewer", Decision 4: Task 4 (logic in Task 1).
- Goal 5, "The alternative switch", Decision 5: Task 5.
- Goal 6, Decision 6: no work; the divergence row stays.
- "Divergences": Task 2. "Tests": Tasks 1 to 3. "To-dos": none.
