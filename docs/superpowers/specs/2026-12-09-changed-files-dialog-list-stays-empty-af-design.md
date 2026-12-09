# Changed Files dialog: list stays empty after an invalid revision; cap the patch pane; batch per-file revert/export

Issue: #27

## Goal

The Changed Files dialog (Compare revisions, `CFileDiffDlg`) behaves correctly and stays
responsive on large comparisons. Four faults are fixed:

1. After an invalid revision and then a valid one, the file list shows the files again.
2. The patch pane ("View Patch>>") shows the patch of the selected files, capped in size, and
   loads it off the UI thread.
3. "Revert to revision …" and "Export selection to..." on many files run in a few batched git
   commands on a background thread, and report all failures in one message box. This holds in the
   Changed Files list (and the Log's file list, which shares its menu) and in the shared file list
   menu (`filelist_actions.rs`: "Revert to this revision", "Revert to parent revision: …" and
   "Export selection to...").
4. The dialog's state, `Repo`, diff model and worker threads are freed when the dialog closes.

Line numbers below are from `main` at 5595d0c. They match the issue's (from 7b9fe6d) for
`filediff.rs`.

## Part 1: the list stays empty after an invalid revision

### Root cause

`build` in `crates/koopagit-dialogs/src/filediff.rs` gives the dialog one shared model,
`rows_model` (line 258). Every reload and filter writes to that model with `set_vec`. When a typed
revision does not resolve, `reload` (line 422) calls `d.set_rows(ModelRc::default())`. That
replaces the dialog's binding with a new empty model. Later reloads fill `rows_model`, which the
dialog no longer shows. The list stays empty until the dialog is reopened. The menu also keeps
working on `rows_model`, so the selection and the shown rows disagree.

### Fix

In the invalid-revision branch of `reload`:

- Keep the message: `d.set_list_text(format!("\"{rev}\" is invalid.").into())`.
- Clear the files: `state.borrow_mut().files.clear()`.
- Call `apply_filter()`. It empties `rows_model`, resets the selection and so clears the diff pane
  through the current-row hook. It keeps the list text, because the text is not empty.
- Ask the patch pane to reload (Part 2), so it shows nothing for the invalid comparison.
- Return.

`d.set_rows` is called once, in `build`, and nowhere else. `state.rev1` and `state.rev2` keep the
last valid pair, as today.

### Regression test

A new test binary, `crates/koopagit-dialogs/tests/compare_reload.rs`, uses `common::init()`
(the testing backend with no event loop) and a temporary repository with two commits that change
`a.txt` and `b.txt`. The test:

1. Opens the dialog with `filediff::open_for_test(dir, &c1, &c2)`.
2. Checks that `dlg.get_rows().row_count()` is 2.
3. Sets `rev1-text` to `foo` and calls `invoke_rev_entered()`. It checks that `list-text` is
   `"foo" is invalid.` and that `dlg.get_rows().row_count()` is 0.
4. Sets `rev1-text` back to `c1` and calls `invoke_rev_entered()`. It checks that `list-text` is
   empty and that `dlg.get_rows().row_count()` is 2, read through the dialog's own `rows`
   property.

Step 4 fails on today's code.

## Part 2: the patch pane

### Behaviour

TortoiseGit's `CFileDiffDlg::FillPatchView` shows the patch of the selected rows. With no row
selected, it shows the whole comparison (`git diff --stat -p`). It passes the whitespace options
of the Diff Options menu. It refreshes 100 ms after the selection changes. KoopaGit follows this:

- **What it shows.** With rows selected, one `git diff --no-color -M <options> <revisions> --
  <paths>`, where `<paths>` are the selected files' paths and, for a rename or a copy, its old path
  too. With no row selected, `git diff --no-color -M --stat -p <options> <revisions> --` for the
  whole comparison. `<revisions>` is built as today's `patch_text` builds it (two revisions, one
  revision, or `-R <rev2>` when version 1 is the working tree). `<options>` are
  `--ignore-space-at-eol`, `--ignore-space-change`, `--ignore-all-space` and
  `--ignore-blank-lines`, each when its Diff Options entry is on. Today they are not passed.
- **When it loads.** Only while the pane is visible: when the pane opens, when the selection of
  the list changes (any change of the selected rows, not only the current row), and after each
  reload. A hidden pane loads nothing.
- **Off the UI thread.** A second `LatestWorker` (`crates/koopagit-dialogs/src/worker.rs`) runs
  the git command. A newer request supersedes an older one, as for the diff pane. The worker reads
  git's output in pieces and kills the git process when the request becomes stale.
- **Capped.** The worker stops reading at 256 KiB. It cuts the text after the last full line
  before the cap, kills git, and adds a last line:
  `[The patch is longer than 256 KiB and was cut here. Open the files in KoopaGitMerge to see all changes.]`
- **While loading.** The pane keeps the previous text until the new text arrives.
- **Errors.** When git fails, the pane shows git's error text, as today.

The patch text is applied with the dialog's weak handle. It is dropped when the dialog is gone.

### Code

- `patch_text` becomes a pure function that builds the argument list, `patch_args(rev1, rev2,
  &DiffOptions, &[String])`, with unit tests for the four revision cases, the options and the
  path list.
- The reading with a cap and a stale check is a method in `koopagit-core`'s `git_cli.rs`,
  `Git::run_capped(&self, args, cap, stop) -> Result<Capped>`,
  where `stop` is checked between reads and `Capped` holds the text and whether it was cut. It has
  unit tests on a real repository: a short patch is returned whole; a patch longer than a small cap
  is cut at a line end and reported as cut.
- `ChangedFilesMenu` gets a second hook, `on_selection`, called from `apply_selection` and
  `reset_selection` when the set of selected rows changed. The Changed Files dialog uses it to
  request the patch. The Log dialog does not set it.
- The `TextEdit` in `crates/koopagit-ui/ui/filediff.slint` stays. The cap bounds its text.

## Part 3: batched Revert and Export

### What stays the same

The menu entries, their labels, their order and which rows they act on do not change. Revert to
version 1 still restores a renamed file under its old name. A path that does not exist at the
revision is still dropped from the index with `git rm --cached --ignore-unmatch` (the working-tree
file stays). Export still writes each file below the chosen folder under its repository path,
skips submodules and folders, and copies from the working tree when version 2 is the working tree.
In the shared file list, "Revert to parent revision: …" still deletes an added file and drops
it from the index, and the "Recycle bin" copies (`RevertWithRecycleBin`) are still made first, on
the UI thread, before the job starts.

### What changes

1. **Few processes.** A revert runs one `git checkout <rev> -- <paths…>` for all paths that exist
   at the revision, and one `git rm --cached --ignore-unmatch -q -- <paths…>` for the rest.
   (`listops::checkout_from` and `listops::unstage_if_present` already take many paths.)
2. **Existence without git.** For "Revert to revision" in Changed Files, which paths exist at the
   revision is read with `gix`, one tree lookup per path on one resolved tree, instead of one
   `git cat-file -e` per file. This is a read-only query, so it uses `gix` per the settled backend
   decision.
3. **Export without git.** Export at a revision reads each blob with `gix` from one resolved tree,
   instead of one `git show <rev>:<path>` per file. The bytes are the raw blob, the same as
   `git show` writes. Files are written one at a time, so only one file is in memory at once.
4. **Long path lists.** The pathspec-via-stdin item has not landed (`Git::command` sets stdin to
   null). The batched commands split their path list so that the paths of one command line take at
   most 24,000 characters. Windows refuses a command line over 32,767 characters, and the rest of
   the line stays well under the remainder. A batch therefore runs one command per chunk, and one
   chunk for any normal selection.
5. **Fallback per file.** When a batched command fails, the job runs that chunk again one path at a
   time. Paths that can be reverted are reverted, and each failing path gets its own error. A
   batch of one path is not run again.
6. **Off the UI thread.** The job runs on a new background thread (`std::thread::spawn`) with its
   own `Git` and `Repo` opened from the working directory. It returns a report to the UI thread
   with `slint::invoke_from_event_loop`. The dialog stays usable while it runs.
7. **One message.** When the job ends, at most one message box shows, titled "KoopaGit":
   - Changed Files, Revert: no message on success, as today. With failures:
     `{n} of {total} files could not be reverted to {rev}:` followed by one line per failed path,
     `<path>: <first line of the error>`.
   - Shared file list, Revert: `{done} files reverted to {rev}.` as today. With failures, the same
     failure lines follow after an empty line, in the same message box.
   - Export (both lists): no message on success, as today. With failures:
     `{n} of {total} files could not be exported:` followed by the failure lines.
   - At most 20 failure lines are listed. More are summed up as `…and {k} more.`
8. **Refresh.** After a revert, the list reloads, as today. The completion callback holds a weak
   reference to the menu. When the dialog is gone, it does nothing.
9. **Overlap.** A second revert started while one runs is not blocked. When git's index lock makes
   it fail, its message names the failure.

### Code

- In `koopagit-core`:
  - `listops::path_chunks(paths, budget)` splits a path list by total length. Unit tests cover an
    empty list, one path over the budget (it gets a chunk of its own), and an exact fit.
  - `listops::revert_batch(git, rev, checkout, unstage) -> BatchReport`, where `BatchReport`
    holds the number of paths done and a list of `(path, error)` pairs. It applies the chunks and
    the per-file fallback. Unit tests on a real repository: a batch of three files is reverted;
    a batch where one path is not in the revision reports that path and still reverts the other
    two.
  - A blob reader on `Repo` that resolves a revision's tree once and returns each path's raw bytes,
    or "missing", or "a submodule". It serves the existence check (item 2) and Export (item 3).
    Unit tests: a file, a missing path, a file in a sub-folder, and a submodule entry.
  - `BatchReport::failure_lines()` returns the failure lines of item 7, with the 20-line limit and
    the `…and {k} more.` line, and has a unit test for that limit. The dialogs add the first line.
- In `koopagit-dialogs`, one small helper runs a job on a thread and calls a callback on the UI
  thread with its result. `ChangedFilesMenu::run` (`A::Revert1 | A::Revert2`, `A::Export`) and
  `FileListMenu::dispatch` (`A::RevertToRev | A::RevertToParent`, `A::Export`) use it.
  `ChangedFilesMenu::export_one` goes.

## Part 4: the `Rc` cycle

### Root cause

`menu.reload` (line 471) holds `reload`. `reload` holds `apply_filter`. `apply_filter` holds
`menu` (line 374). These three never reach a count of zero, so the menu's `state`, `Repo`, the
rows and the diff-pane hook (with the diff worker and its thread) outlive the dialog.

### Fix

`apply_filter` captures `Rc::downgrade(&menu)` and upgrades it when it runs. When the upgrade
fails, it returns. `ChangedFilesMenu::reload` keeps its strong `Rc<dyn Fn()>`, because the Log
dialog passes a closure there that nothing else holds. After the change, every closure that holds
`menu`, `reload` or `apply_filter` strongly is owned by the dialog's callbacks, and every closure
that refers back to the dialog or the menu uses a weak handle. The new patch worker and the batch
callbacks follow the same rule.

The build checks the dialog by reading `build` once more for other strong loops, such as a
`LatestWorker` apply closure that captures the menu. It adds no test for this part.

## Divergences

`docs/divergences.md` gets one row for Compare Revisions (Changed Files), or the existing row is
extended. It says:

- TortoiseGit: the patch window shows the whole patch; a revert or export failure asks
  "Ignore / Abort" per file, and the work runs on the UI thread.
- KoopaGit: the patch pane stops at 256 KiB with a note; a revert or export runs in the
  background and lists all failures in one message.
- Reason: a large comparison froze the dialog, and one message box per file is slow to dismiss.

The shared file list's Revert and Export get the same note in its row.

## How the build checks it

- `cargo test -p koopagit-dialogs --test compare_reload` passes, and its step 4 fails on the code
  before the fix.
- `cargo test -p koopagit-core` passes with the new unit tests.
- `cargo test -p koopagit-dialogs --test compare_live --test log_live` still pass.
- The workspace's `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and
  `cargo test` pass.

## Out of scope

- Passing paths to git on stdin. That is a separate item. When it lands, `path_chunks` can go.
- A virtualised patch view. The cap bounds the text instead.
- A progress window for Revert or Export. TortoiseGit has none here.
- Moving `changed_files` (the list itself) off the UI thread.
- Changes to `.github/workflows/`. None are needed.

## To-dos

None.

## Decisions

### Decision 1: How is the list fixed after an invalid revision?

- **Empty the shared model.** Clear the files and run the filter, so the one model stays bound.
- **Re-bind the model on each reload.** Call `set_rows(rows_model)` again after a valid reload.

**Recommended:** empty the shared model.
**Chosen:** empty the shared model.
**Why:** the menu reads `rows_model` too, so the dialog and the menu must always share it.
Re-binding would still let the two drift between reloads.

### Decision 2: What does the patch pane show?

- **The selected files, or the whole comparison when nothing is selected.** As TortoiseGit's
  `FillPatchView`.
- **The current file only.**
- **The whole comparison, capped.** As today, with a cap.

**Recommended:** the selected files, or the whole comparison when nothing is selected.
**Chosen:** the selected files, or the whole comparison when nothing is selected.
**Why:** it matches TortoiseGit, and it keeps the text small in the common case, since the dialog
opens with the first file selected.

### Decision 3: How large may the patch text be?

- **256 KiB, cut at a line end, with a note.**
- **1 MiB**, the diff pane's file limit (`MAX_DIFF_BYTES`).
- **No cap**, only off the UI thread.

**Recommended:** 256 KiB.
**Chosen:** 256 KiB.
**Why:** the pane is a plain `TextEdit` that lays out all of its text, and a few thousand lines
is the most it shows without lag. The note tells the person where to see the rest.

### Decision 4: How does the patch load off the UI thread?

- **A second `LatestWorker`.** The newest request wins, and a stale git process is killed.
- **A plain thread per request.**

**Recommended:** a second `LatestWorker`.
**Chosen:** a second `LatestWorker`.
**Why:** the diff pane already uses it, it drops stale results on both threads, and quick
selection changes start one git process at a time.

### Decision 5: How are Revert and Export batched?

- **One `git checkout` and one `git rm --cached` per chunk of paths; existence and Export through
  `gix`.**
- **`git cat-file --batch` for existence and Export, git for the rest.**
- **Keep one command per file, on a background thread.**

**Recommended:** one checkout and one `rm --cached` per chunk; `gix` for reads.
**Chosen:** one checkout and one `rm --cached` per chunk; `gix` for reads.
**Why:** CLAUDE.md settles that mutating work shells out to git and read-only queries use `gix`.
Reading blobs with `gix` starts no process at all, and the checkout already takes many paths.

### Decision 6: What happens when a batched command fails?

- **Run that chunk again one path at a time.** Good paths are reverted, and each bad path is named.
- **Report the batch's error only.** Nothing in the chunk is reverted.

**Recommended:** run the chunk again one path at a time.
**Chosen:** run the chunk again one path at a time.
**Why:** today one bad path does not stop the others, and the person needs to know which files
failed. The slow path runs only when something fails.

### Decision 7: How are long path lists handled before the stdin item lands?

- **Split the list into chunks of at most 24,000 characters of paths.**
- **Wait for the stdin item.**

**Recommended:** split into chunks.
**Chosen:** split into chunks.
**Why:** batching puts every path on one command line, which per-file commands never did. Without
a limit, a large selection would fail on Windows. The split is small and goes when stdin lands.

### Decision 8: How are failures reported?

- **One message box at the end, listing up to 20 failed paths.**
- **TortoiseGit's "Ignore / Abort" per failed file.**
- **A progress window with the output.**

**Recommended:** one message box at the end.
**Chosen:** one message box at the end.
**Why:** the issue asks for one aggregated message. A per-file question cannot be asked from a
background job without blocking it, and TortoiseGit shows no progress window here. The divergence
is recorded.

### Decision 9: Where is the `Rc` cycle broken?

- **`apply_filter` holds a `Weak` to the menu.**
- **`ChangedFilesMenu::reload` holds a `Weak` closure.**

**Recommended:** `apply_filter` holds a `Weak` to the menu.
**Chosen:** `apply_filter` holds a `Weak` to the menu.
**Why:** the Log dialog passes `set_reload` a closure that only the menu holds. A weak `reload`
would drop it at once, and the Log's Revert would stop refreshing the list.
