# Commit dialog and file lists: batch toggles on large selections, cap multi-file diff launches, load status off the UI thread

Issue: #42

## Goal

The Commit dialog and the shared file list stay responsive with 20,000 changed files:

1. Space on a large selection changes every selected check mark and then updates the dialog once.
2. Enter or "Compare" on many selected files asks first, as TortoiseGit does, before it opens one diff viewer per file.
3. The Commit dialog reads the status and the line counts on a background thread. The list shows "Please wait..." while it loads.
4. The Working Tree dialog, the "References commit is on" dialog and the Add command do their git work off the UI thread.
5. Apply Patches updates its list in place, and checks a patch file's size before it reads the file.

A checkbox click and a keystroke in the message keep not re-reading the status. This is true today and stays true.

Line numbers in the issue are from commit 7b9fe6d. The code they name has not moved since then.

## Design

### 1. Space toggles a selection in one batch

`crates/koopagit-dialogs/src/filelist_actions.rs`:

- The toggle hook takes all rows at once. `ToggleHook` becomes `Rc<dyn Fn(&[usize], bool)>`, and `FileListMenu::set_on_toggle` takes `impl Fn(&[usize], bool) + 'static`.
- `FileListMenu::space` works out the rows and the new state as today: the current row's state flipped, applied to the whole selection when the current row is in it, else to the current row only. It sets the model rows whose `checked` differs, then calls the hook **once** with every row (in selection order). It does not call the hook when there is no current row.

Each user of the hook applies the whole batch and then refreshes its derived state once:

- **Commit dialog** (`commit.rs`). A new helper `fn set_checked(items: &mut [Item], rows: &[usize], checked: bool)` sets `checked` on each row that is in range. One closure, `toggle_rows(rows, checked)`, calls it and then `sync(false)` once. The checkbox click (`on_row_toggled`) calls `toggle_rows(&[i], c)`. The list's Space hook calls `toggle_rows(rows, checked)` directly; it no longer goes through `invoke_row_toggled` per row.
- **Pick-files dialogs** (`fileops.rs`, used by Add and others). The same shape: the Space hook sets `checked` on every row with `set_checked`, then updates the stats text once. The checkbox click keeps its one-row path through the same helper.
- **Test harness** `tests/keyboard_lists.rs`: its hook loops over the rows and calls `invoke_row_toggled` per row, so the test keeps checking the window callback.

### 2. Many diffs ask first

TortoiseGit's `CGitStatusListCtrl::CheckMultipleDiffs` (recorded in `docs/spec/spec-menus.md` §1.6) asks before it opens many diff viewers. It asks when the number of selected rows is greater than `max(3, NumDiffWarning)`, where `NumDiffWarning` is a DWORD setting with default 10. The answer is Yes / No. Only Yes goes on.

KoopaGit adds the same check to the shared file list:

- A new method `FileListMenu::check_multiple_diffs(&self, count: usize, then: impl FnOnce(&FileListMenu) + 'static)`. When `count` is greater than the limit, it asks through `confirm` and runs `then` on Yes. Otherwise it runs `then` at once. The limit is read with `Settings::load_default().dword("NumDiffWarning", 10)`, floored at 3.
- The question text is `You have selected %d items to show the diff for.\nFor each item a diff viewer will be started.\nDo you really want to proceed?` with `%d` replaced by the count. This is TortoiseGit's `IDS_STATUSLIST_WARN_MAXDIFF`. The build compares it with the upstream string table (`src/Resources/TortoiseProcENG.rc`) when it can reach it, and uses the upstream wording if it differs.
- The check runs before these launches:
  - **Enter** (`FileListMenu::activate`), when the dialog set an Enter hook. Enter on one row never asks.
  - The context-menu actions **Compare** (`A::Compare`), **Compare with working tree** and **Compare with parent and working tree** (`A::CompareWc`, `A::CompareParentWc`), and **Compare two revisions** (`A::CompareTwoRevisions`).
- **Unified diff** (`A::GnuDiff1`, `A::GnuDiff2Revisions`) does not ask, as in TortoiseGit.
- With No, nothing is launched and the selection stays as it is.

### 3. The Commit dialog loads its file list on a worker

TortoiseGit loads the Commit dialog's list in `StatusThread`. KoopaGit uses the existing `worker::LatestWorker`, so the newest load wins and older results are dropped.

**The load function.** `load_items` becomes a function that needs nothing from the UI thread. It takes the opened `Repo` and a `LoadRequest` with plain values:

- `filters` (the relative paths, empty for the whole project), `show_unversioned`, `amend`, `has_head`;
- `select_files` (`SelectFilesForCommit`) and `skip_missing` (`AutoSelectMissingFiles`), read on the UI thread when the request is made;
- `check_unversioned`: true for the first load only (see below).

It returns a `Loaded` value: the items, the numstat map, and `has_unversioned`. The numstat base is `HEAD~1` in amend mode and `HEAD` otherwise, and the map is empty when there is no HEAD.

**The amend merge** uses a `HashSet<&str>` (or `HashSet<String>`) of the status paths. It no longer runs `entries.iter().any(..)` once per file of HEAD.

**One worker per dialog.** `show` spawns one `LatestWorker<LoadRequest>`. Its `init` opens the repository with `Repo::discover(workdir)`. A failed open makes every load return an empty list, as today's `on_refresh` gives up.

**What runs on the worker:**

- the first load when the dialog opens;
- F5 and every other `invoke_refresh` (the "Show unversioned files" and "Show whole project" check boxes, and the reload after each list action through `FileListHost.refresh`);
- the reload after the amend toggle (it already goes through `invoke_refresh`).

**The loading state.**

- A new `in property <bool> loading` on `CommitDialog`. It is true from each request until its result is applied.
- While it is true, the file list shows "Please wait..." (see the file list below), the Commit button is disabled, and the "Check:" links are disabled. `sync` does this from Rust: it sets `ok_enabled` to false and every `link_enabled` entry to false while loading. `on_commit` and `on_check_links` return at once while loading, so a keyboard shortcut cannot commit a half-loaded list.
- `commit.slint` changes by one binding only: `busy: root.loading;` on the `FileList`. Nothing else in that file changes, because the layout fix for issue #14 is in flight there.

**Applying a result** (on the UI thread):

- When it is not the first load, the old check marks are kept: the map from path to `checked` is taken from the current items at this moment, not when the request was made. A check mark the user set while the load ran is therefore kept.
- The items and numstat replace the old ones, `sync(true)` runs, and `loading` becomes false.
- After the first load only: when the list is empty, no merge is active, "Show unversioned files" is off and `has_unversioned` is true, the dialog shows today's notice "No files were changed or added since\nthe last commit.\nDo you want to see the unversioned files?". The worker finds `has_unversioned` with the status call that today runs on the UI thread. It runs that call only when the request has `check_unversioned` set and the list came back empty.

The dialog window opens before the first load finishes. The message editor, author and other fields are filled at once, as today.

**The shared file list** (`crates/koopagit-ui/ui/common.slint`, `FileList`):

- A new `in property <bool> busy: false` and `in property <string> busy-text: "Please wait..."` (TortoiseGit's `IDS_STATUSLIST_BUSYMSG`).
- While `busy` is true, the rows are hidden and `busy-text` is shown centred in the list area, in the same style as an empty list's text. Clicks, Space and the context menu do nothing, as when `enabled` is false. The model keeps its rows, so the selection is not lost on F5.

### 4. Working Tree, "References commit is on" and Add

**Working Tree dialog** (`workingtree.rs`):

- The `refresh` closure sends a request to a `LatestWorker` instead of calling `status` and `numstat` itself. The request holds `show_unversioned`, `show_ignored`, `show_staged`, `whole` and the filters, read from the dialog when the request is made.
- The worker runs the status, the filter and `numstat("HEAD")`, and returns the items, the numstat map and the summary text. The UI thread then sets the model, the summary and `list_menu.after_rebuild()`, as today.
- This covers the open, F5, each of the "Show unversioned" / "Show ignored" / "Show staged" / "Show whole project" check boxes, the Commit button's refresh and the reload after each list action.
- `WorkingTreeDialog` (`crates/koopagit-ui/ui/dialogs.slint`) gets `in property <bool> loading`, bound to its `FileList`'s `busy`.

**"References commit is on" dialog** (`extras.rs`, `load`):

- `rev_parse`, the `git log -1` subject and `refs_containing` run on a `LatestWorker`. The request is the revision text. A new request (a new revision entered) makes an older result stale.
- While the lookup runs, the subject is cleared, the list is empty and the empty text is "Please wait...". The result then sets the subject, the empty text and the refs, and applies the filter, as today.

**Add** (`fileops.rs`, the "Add as Symlink" button):

- Today, up to 50 `git hash-object -w` processes run before the Add progress window opens. They move to the moment the user clicks "Add as Symlink", as in TortoiseGit, where the button's handler does the work.
- The button is still offered only when there are 1 to 50 files, as today (more than 50 files have never shown it).
- `ProgressJob` gets an optional first step that builds its git commands on the job's worker thread before it runs them. `PostAction` gets a matching optional field. For "Add as Symlink" the step runs `git hash-object -w -- <file>` per file and makes one `update-index --add --cacheinfo 120000,<blob>,<file>` command per file (`misccmds::add_symlink_args`). The step is a plain `fn` pointer with its file list as data, so `PostAction` stays `Clone` and `Debug`.
- When a `hash-object` call fails, the follow-up progress window shows the error and runs no `update-index` command.

### 5. Apply Patches

`crates/koopagit-dialogs/src/applypatch.rs`:

- The dialog keeps one `Rc<VecModel<PatchRow>>`, set on the window once. `refresh` changes it in place: when the row count is unchanged, it calls `set_row_data` only for rows whose name, check mark or state differs. When the count changed (patches added or removed), it calls `set_vec` once.
- `refresh` sets `log_text` only when the log changed since the last call. `Shared` keeps a counter that `log_line` increases, and the dialog remembers the last counter it showed. The whole log string is no longer cloned on every refresh.
- Showing a patch (`on_row_selected`) reads `std::fs::metadata(path).len()` first. Above 2 MiB it shows "The file is too big to be shown." and does not read the file. A metadata error is shown as today's read error is.

### Tests

- `filelist_actions.rs`: `list_keys` asserts that Space calls the hook **once** with rows `[0, 1, 2]` and `true`, and that the model rows end checked. A new test runs Space on a selection where some rows are already checked, and asserts the model state matches what per-row toggles gave before.
- `commit.rs`: a test that `set_checked` with a batch of rows gives the same items as calling it once per row, including an out-of-range row (ignored). A test of `load_items` on a temp repository: the amend merge adds HEAD's files that the status does not list, once each, and the list is sorted.
- `filelist_actions.rs`: a test of the diff limit as a pure function (`fn exceeds_diff_limit(count, setting) -> bool`): 10 selected with the default does not ask, 11 asks, and a setting of 1 asks above 3.
- `applypatch.rs`: a test of the in-place row update (unchanged rows are not rewritten), and a test that a file above 2 MiB gives the "too big" text without being read.
- `tests/keyboard_lists.rs` keeps passing with the new hook shape.

## To-dos

None.

## Decisions

### Decision 1: How does Space hand a large selection to the dialog?

- **One hook call with all rows.** The hook takes a slice. The dialog updates its items and syncs once.
- **Keep the per-row hook and add a "batch done" hook.** The dialog skips its sync per row and syncs on the second hook. Two hooks must be kept in step.

**Recommended:** one hook call with all rows.
**Chosen:** one hook call with all rows.
**Why:** it is one change in three call sites. The work per Space becomes selected + items instead of selected × items.

### Decision 2: What happens on Enter or Compare with many files selected?

- **Ask first, as TortoiseGit's `CheckMultipleDiffs`.** Yes / No above `max(3, NumDiffWarning)` files, default 10.
- **Open at most N viewers, silently.** The user loses files without being told.

**Recommended:** ask first.
**Chosen:** ask first.
**Why:** it is TortoiseGit's behaviour, and the project's own spec (`docs/spec/spec-menus.md` §1.6) already records it.

### Decision 3: What does the file list show while the status loads?

- **"Please wait..." in the list, with the old rows kept in the model.** The selection survives F5, and the Commit button is disabled.
- **Clear the list while loading.** The selection is lost on every reload.
- **Keep showing the old rows, with no loading state.** The user can commit a list that is about to change.

**Recommended:** "Please wait..." with the rows kept.
**Chosen:** "Please wait..." with the rows kept.
**Why:** it matches TortoiseGit's busy list (`IDS_STATUSLIST_BUSYMSG`) and keeps the selection across reloads.

### Decision 4: Which check marks win when a reload finishes?

- **The marks at the time the result arrives.** A click made during the load is kept.
- **The marks at the time the request was made.** A click made during the load is lost.

**Recommended:** the marks at the time the result arrives.
**Chosen:** the marks at the time the result arrives.
**Why:** the list stays usable while it loads only if no click is lost.

### Decision 5: Where does the "Add as Symlink" hashing run?

- **When the button is clicked, on the follow-up progress window's thread.** Nothing is hashed unless the user asks for it.
- **On a background thread while the Add runs.** It still hashes files that are rarely used, and needs a way to update the button later.
- **One `git hash-object -w --stdin-paths` call before the window opens.** One process instead of 50, but still before the window appears.

**Recommended:** when the button is clicked.
**Chosen:** when the button is clicked.
**Why:** TortoiseGit does the work in the button's handler, and no work runs before the Add window opens.

### Decision 6: How does Apply Patches update its list?

- **One model, changed in place.** Only changed rows are written, and the log is set only when it changed.
- **Keep rebuilding the model, but less often.** The cost per refresh stays the same.

**Recommended:** one model, changed in place.
**Chosen:** one model, changed in place.
**Why:** the work per refresh then follows what changed, not the number of patches and the log's length.
