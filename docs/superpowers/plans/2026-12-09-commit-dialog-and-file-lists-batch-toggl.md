# Commit dialog and file lists: batch toggles, diff-launch check, status off the UI thread

**Goal:** the Commit dialog and the shared file list stay responsive with 20,000 changed files.

**Spec:** `docs/superpowers/specs/2026-12-09-commit-dialog-and-file-lists-batch-toggl-design.md`

## Drift

- The upstream string `IDS_STATUSLIST_WARN_MAXDIFF` in `src/Resources/TortoiseProcENG.rc` reads
  "You have selected %d items to show the diff for.\nFor every of these items a new instance of the
  diff viewer will be started.\nDo you really want to show the diff for so many items at once?".
  It differs from the spec's text, so the build uses the upstream wording, as spec §2 allows.
- The spec places `WorkingTreeDialog` in `crates/koopagit-ui/ui/dialogs.slint`. It lives in
  `files.slint` and `dialogs.slint` only re-exports it. The `loading` property goes in `files.slint`.
- `commit.rs` has no test module today. The new tests add one.

## Global constraints

- Busy text: "Please wait..." (`IDS_STATUSLIST_BUSYMSG`).
- Diff limit: ask when count > `max(3, NumDiffWarning)`, `NumDiffWarning` default 10, Yes / No.
- Patch size limit: 2 MiB (2 * 1024 * 1024 bytes), text "The file is too big to be shown.".
- `commit.slint` changes by one binding only: `busy: root.loading;` on its `FileList`.
- "Add as Symlink" is offered for 1 to 50 files only, as today.
- Checkbox clicks and message keystrokes never re-run the status.

## File list

- `crates/koopagit-dialogs/src/filelist_actions.rs`: batch toggle hook, diff-limit check.
- `crates/koopagit-dialogs/src/filelist.rs`: `set_checked` helper shared by the dialogs.
- `crates/koopagit-dialogs/src/commit.rs`: batched toggles, worker load, loading state.
- `crates/koopagit-dialogs/src/fileops.rs`: batched toggles in pick-files, symlink step at click time.
- `crates/koopagit-dialogs/src/workingtree.rs`: status and numstat on a worker.
- `crates/koopagit-dialogs/src/extras.rs`: "References commit is on" lookup on a worker.
- `crates/koopagit-dialogs/src/progress.rs`: optional `prepare` step on `ProgressJob` and `PostAction`.
- Every other `ProgressJob { .. }` / `PostAction { .. }` literal: the new field set to `None`.
- `crates/koopagit-dialogs/src/applypatch.rs`: in-place model, log counter, size check.
- `crates/koopagit-dialogs/tests/keyboard_lists.rs`: hook takes a slice.
- `crates/koopagit-ui/ui/common.slint`: `FileList` `busy` and `busy-text`.
- `crates/koopagit-ui/ui/commit.slint`: `loading` property and the `busy` binding.
- `crates/koopagit-ui/ui/files.slint`: `WorkingTreeDialog.loading` bound to its list's `busy`.

## Tasks

### Task 1: batched Space toggle

Space on a selection calls the dialog's toggle hook once with every row, and each dialog syncs once.
Spec §1 and the `filelist_actions.rs` / `commit.rs` tests. Files: `filelist_actions.rs`,
`filelist.rs`, `commit.rs`, `fileops.rs`, `tests/keyboard_lists.rs`. Produces
`filelist::set_checked(items: &mut [Item], rows: &[usize], checked: bool)` (out-of-range rows
ignored) and `FileListMenu::set_on_toggle(impl Fn(&[usize], bool))`. In `commit.rs` a
`toggle_rows` closure runs `set_checked` then `sync(false)` once; `on_row_toggled` uses it.

### Task 2: ask before many diffs

Enter and the Compare actions ask first above the limit. Spec §2 and the `exceeds_diff_limit`
test. File: `filelist_actions.rs`. Produces `fn exceeds_diff_limit(count: usize, setting: u32) ->
bool`, `fn max_diff_text(count: usize) -> String` and
`FileListMenu::check_multiple_diffs(&self, count, then)`. `activate` and the actions `Compare`,
`CompareWc`, `CompareParentWc`, `CompareTwoRevisions` run their launches through it.
`GnuDiff1` and `GnuDiff2Revisions` do not ask.

### Task 3: Commit dialog list loads on a worker

The Commit dialog's status and numstat run on one `LatestWorker` per dialog, with "Please wait..."
in the list while it loads. Spec §3 and the `load_items` test. Files: `commit.rs`, `common.slint`,
`commit.slint`. Produces `struct LoadRequest` (filters, show_unversioned, amend, has_head,
select_files, skip_missing, check_unversioned, workdir-free), `struct Loaded { items, numstat,
has_unversioned }`, `fn load_items(repo: &Repo, req: &LoadRequest) -> Loaded`, and the `FileList`
properties `busy` and `busy-text`. The amend merge uses a `HashSet` of status paths. Check marks
are merged at apply time. `sync` disables OK and the "Check:" links while loading; `on_commit`
and `on_check_links` return at once while loading.

### Task 4: Working Tree dialog loads on a worker

Spec §4, "Working Tree dialog". Files: `workingtree.rs`, `files.slint`. Produces a
`WorkingTreeRequest` with the four check boxes and the filters, and a pure
`fn load(repo: &Repo, req) -> (Vec<Item>, numstat)` run on the worker. The UI thread sets the
model, the summary and `after_rebuild`, and `loading` drives the list's busy state.

### Task 5: "References commit is on" lookup on a worker

Spec §4, "References commit is on". File: `extras.rs`. Produces a pure
`fn lookup(repo: Option<&Repo>, rev: &str) -> (subject, refs, empty_text)` run on a
`LatestWorker<String>`. While it runs the subject and list are cleared and the empty text is
"Please wait...".

### Task 6: "Add as Symlink" hashes at click time

Spec §4, "Add". Files: `progress.rs`, `fileops.rs`, and the literals of `ProgressJob` and
`PostAction` elsewhere. Produces `progress::Prepare { build: fn(&Git, &[String]) ->
Result<Vec<Vec<String>>, String>, files: Vec<String> }`, `ProgressJob.prepare: Option<Prepare>`,
`PostAction.prepare: Option<Prepare>` and `PostAction::prepared(label, when, prepare)`. The step
runs on the progress thread before `commands`. An error is written to the output and no command
runs. `fileops::symlink_commands` is the `fn` for "Add as Symlink".

### Task 7: Apply Patches updates in place

Spec §5 and the `applypatch.rs` tests. File: `applypatch.rs`. Produces
`fn sync_rows(model: &VecModel<PatchRow>, rows: &[PatchRow])` (set_row_data on changed rows,
set_vec on a count change), `Shared.log_version` increased by `log_line`, and
`fn patch_text(path: &Path) -> String` that checks the size with `metadata` before reading.

## Spec coverage

- §1: Task 1. §2: Task 2. §3 (worker, loading state, file list busy): Task 3.
- §4 Working Tree: Task 4. §4 References: Task 5. §4 Add: Task 6. §5: Task 7.
- Tests section: Tasks 1, 2, 3 and 7. `keyboard_lists.rs`: Task 1.
- To-dos: none.
