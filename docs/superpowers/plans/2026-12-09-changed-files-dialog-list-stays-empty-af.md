# Task plan: Changed Files dialog fixes (#27)

**Goal:** the Changed Files dialog keeps its list bound after an invalid revision, loads a capped
patch off the UI thread, runs Revert and Export as batched background jobs with one message, and
frees its state when it closes.

**Spec:** `docs/superpowers/specs/2026-12-09-changed-files-dialog-list-stays-empty-af-design.md`

## Drift

- The spec's line numbers match the tree at a61a038. No code drift.
- The shared file list's "Revert to this revision" and "Revert to parent revision" do not reload
  the list today. Part 3 item 8 says "the list reloads, as today"; for the shared list that means
  it still does not reload. Only Changed Files (and the Log's file list through its menu) reloads.
- `Error::GitFailed` displays as `git <args> failed (exit code …):` on its first line, which names
  no cause. The batch report stores git's first stderr line for a git failure, and the error's text
  for anything else, so the failure line says why the path failed.
- The spec names no home for the Export loop. It goes in `koopagit-core` as
  `listops::export_files`, beside `revert_batch`, so both are tested on a real repository and both
  dialogs share it.
- The patch pane passes the selected paths on the git command line, which the spec's Part 2 does
  not bound. A large selection would pass Windows' limit, so the patch worker runs one `git diff`
  per `path_chunks` chunk until the cap.
- Sorting paths into the checkout and unstage lists lives in `koopagit-core` as
  `listops::split_by_presence`, so it is tested on a real repository.
- The live Revert test also passes on the old synchronous code: it guards the result of the move
  to a background thread, not the move itself.

## Global constraints

- `d.set_rows` is called once, in `build`, and nowhere else.
- Invalid revision text: `"{rev}" is invalid.`
- Patch cap: 256 KiB, cut after the last full line, then the line
  `[The patch is longer than 256 KiB and was cut here. Open the files in KoopaGitMerge to see all changes.]`
- Patch with rows selected: `git diff --no-color -M <options> <revisions> -- <paths>`; with none:
  `git diff --no-color -M --stat -p <options> <revisions> --`. Options: `--ignore-space-at-eol`,
  `--ignore-space-change`, `--ignore-all-space`, `--ignore-blank-lines`.
- Path chunks: at most 24,000 characters of paths per command line.
- Message box title "KoopaGit". At most 20 failure lines, then `…and {k} more.`
- Changed Files revert failure header: `{n} of {total} files could not be reverted to {rev}:`
- Shared list revert: `{done} files reverted to {rev}.`, then an empty line and failure lines.
- Export failure header: `{n} of {total} files could not be exported:`
- Every closure that refers back to the dialog or the menu holds a weak handle.
- Menu entries, labels, order and the rows they act on do not change.

## File list

- `crates/koopagit-dialogs/src/filediff.rs`: the dialog: list reload, patch requests, weak
  handles, the batched Revert and Export of `ChangedFilesMenu`.
- `crates/koopagit-dialogs/tests/compare_reload.rs`: new regression test for Part 1.
- `crates/koopagit-core/src/git_cli.rs`: `Git::run_capped` and `Capped`.
- `crates/koopagit-core/src/listops.rs`: `path_chunks`, `BatchReport`, `revert_batch`,
  `export_files`.
- `crates/koopagit-core/src/compare.rs`: the blob reader on `Repo` (`RevTree`, `TreeBlob`).
- `crates/koopagit-dialogs/src/worker.rs`: `background`, run a job on a thread and its result on
  the UI thread.
- `crates/koopagit-dialogs/src/filelist_actions.rs`: shared list Revert and Export as jobs.
- `docs/divergences.md`: the Compare Revisions row and the file list row.

## Tasks

### Task 1: the file list after an invalid revision

Deliverable: an invalid then valid revision shows the files again, and the dialog no longer keeps
itself alive through the menu. Spec: Part 1 and Part 4. Files: `filediff.rs`,
`tests/compare_reload.rs`. The invalid branch of `reload` clears `state.files` and calls
`apply_filter` instead of `set_rows`. `apply_filter` captures `Rc::downgrade(&menu)` and returns
when the upgrade fails. The test is written first and its step 4 fails before the fix. The other
closures of `build` are read once for strong loops. Produces nothing new for later tasks.

### Task 2: the patch pane

Deliverable: "View Patch>>" shows the selected files' patch (or the whole comparison with nothing
selected), with the Diff Options whitespace flags, capped at 256 KiB and loaded by a second
`LatestWorker`. Spec: Part 2 and the patch half of Divergences. Files: `git_cli.rs`, `filediff.rs`,
`docs/divergences.md`. Produces `Git::run_capped(&self, args, cap: usize, stop: impl Fn() -> bool)
-> Result<Capped>`, where `Capped { text: String, cut: bool }` reads stdout in pieces, kills git
when `stop` holds or the cap is passed, and returns `GitFailed` when git fails. `patch_args(rev1,
rev2, &DiffOptions, &[String]) -> Vec<String>` replaces `patch_text`. `ChangedFilesMenu` gets
`set_on_selection(f)` and remembers the last selected rows, so `apply_selection` and
`reset_selection` call the hook only when the set changed. A `request_patch` closure (weak menu,
weak dialog) does nothing while the pane is hidden, shows an empty pane when the list has no
files, and else submits the arguments. It runs when the pane opens, on the selection hook and at
the end of each reload, the invalid branch included.

### Task 3: batched revert and export in the core

Deliverable: the core functions that revert and export many paths with few processes. Spec:
Part 3 "What changes" items 1 to 5 and 7, and "Code" for `koopagit-core`. Files: `listops.rs`,
`compare.rs`. Produces:
- `listops::path_chunks(paths: &[String], budget: usize) -> Vec<&[String]>`, counting each path's
  UTF-16 length plus one separator; a path over the budget gets its own chunk.
- `listops::PATH_BUDGET = 24_000`.
- `BatchReport { done: usize, failed: Vec<(String, String)> }` with `failure_lines() ->
  Vec<String>` (20 lines, then `…and {k} more.`).
- `listops::revert_batch(git, rev, checkout: &[String], unstage: &[String]) -> BatchReport`: one
  `checkout_from` and one `unstage_if_present` per chunk, a failed chunk of more than one path run
  again path by path.
- `Repo::rev_tree(rev) -> Result<RevTree>` and `RevTree::blob(path) -> Result<TreeBlob>`, where
  `TreeBlob` is `Bytes(Vec<u8>)`, `Missing` or `Submodule`.
- `listops::export_files(repo: &Repo, rev: &str, paths: &[String], dir: &Path) -> BatchReport`:
  `rev` empty copies from the working tree; else each blob is read from one tree and written one
  at a time; submodules are skipped and not counted.

### Task 4: Revert and Export as background jobs

Deliverable: both menus run Revert and Export on a background thread and show at most one
message. Spec: Part 3 items 6 to 9, "Code" for `koopagit-dialogs`, and the revert/export half of
Divergences. Files: `worker.rs`, `filediff.rs`, `filelist_actions.rs`, `docs/divergences.md`.
Produces `worker::background(job, done)`: `job` runs on a new thread, and `done` runs on the UI
thread with its result (kept in a thread-local map, as `LatestWorker` keeps its `apply`).
`ChangedFilesMenu::run` sorts paths by `RevTree::blob` into checkout and unstage lists in the job
(the old name for Revert1 of a rename), calls `revert_batch`, then on the UI thread shows the
failure message and reloads through a weak menu. Export calls `export_files`.
`ChangedFilesMenu::export_one` goes. `FileListMenu::dispatch` makes the trash copies first, then
the job deletes added files for "Revert to parent", calls `revert_batch` and shows the count
message. Export calls `export_files` with the shown revision. A new test binary drives a Revert
on the running event loop and checks the file content and the reloaded list.

## Spec coverage

- Part 1 (fix, regression test): Task 1.
- Part 2 (behaviour, code): Task 2.
- Part 3 (core functions): Task 3. (Jobs, messages, refresh, overlap): Task 4.
- Part 4: Task 1.
- Divergences: Task 2 (patch) and Task 4 (revert and export).
- How the build checks it: Tasks 1 to 3 add the tests, and `verify` runs at the end.

## To-dos

None.
