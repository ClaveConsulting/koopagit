# LFS Locks dialog and force unlock

Issue: #96

## Goal

`/command:lfslocks` opens TortoiseGit's LFS Locks dialog (`CLFSLocksDlg`, `IDD_LFS_LOCKS`).
Today it runs `git lfs locks` in a progress window (`crates/koopagit-dialogs/src/misc.rs:117-119`).
Lock and unlock of files also change:

1. The dialog lists every LFS lock of the repository, with the path, its extension and the lock
   owner. It loads on a worker thread. F5 reloads, except while a load runs.
2. The list has check boxes, "Select/deselect all", a "Force" check box and an "Unlock" button,
   as upstream. Its context menu uses `PopMask::LFS_LOCKS_DLG` (spec-menus §1.2), so it offers
   "LFS Unlock" on the selected rows.
3. `/command:lfsunlock /force` passes `--force` to `git lfs unlock`. A failed unlock offers a
   "Force unlock" button in the progress window, as upstream does.
4. Lock and unlock of several paths run as one progress job. Every path is tried, and the job
   ends with one result line.
5. The lock list that the dialog reads is what its file-list menu uses to choose between
   "LFS Lock" and "LFS Unlock".

## Upstream behaviour this follows

Read in TortoiseGit master: `src/TortoiseProc/LFSLocksDlg.cpp`,
`src/TortoiseProc/Commands/LFSCommands.cpp`,
`src/TortoiseProc/ProgressCommands/LFSSetLockedProgressCommand.cpp`,
`src/Git/TGitPath.cpp` (`FillLFSLocks`, `ParserFromLFSLocks`),
`src/Git/GitStatusListCtrl.cpp`, `src/TortoiseProc/GitProgressList.cpp`,
`src/TortoiseProc/GitProgressDlg.cpp` and `src/Resources/TortoiseProcENG.rc`.

- **Layout** (`IDD_LFS_LOCKS`, caption "LFS Locks", resizable): the list fills the window. Under
  it, from left to right: the three-state check box "Select/deselect &all", the check box
  "&Force", and the buttons "&Unlock", "Cancel" and "Help". There is no OK button. The title is
  set by `CAppUtils::SetWindowTitle` with the working tree folder.
- **The list** is a `CGitStatusListCtrl` with check boxes:
  `Init(GITSLC_COLEXT | GITSLC_COLLFSLOCK, L"LFSLocksDlg", GITSLC_POPLFSLOCK | GITSLC_POPLFSUNLOCK, true, true, …)`.
  The shown columns are the path, "Extension" and "LFS Lock Owner" (`IDS_STATUSLIST_COLLFSLOCK`).
  The column chooser also allows "File name", "Size" and "Last modified". Double-click does
  nothing (`m_bEnableDblClick = false`). Enter still diffs the selected rows, as in every
  `CGitStatusListCtrl`.
- **Loading** (`LocksThread`, on a worker thread): it disables "Force", "Unlock" and
  "Select/deselect all", and clears the list. It reads the locks only when the repository uses
  LFS (`HasLFS`: the `lfs` folder exists in the git folder). It then shows only the locked
  paths (`Show(GITSLC_SHOWLFSLOCKS)`), all unchecked, and enables "Force" and
  "Select/deselect all" again. "Unlock" is enabled by the list while at least one row is checked
  (`SetConfirmButton`).
- **Reading the locks** (`FillLFSLocks`): runs `git lfs locks --json`. A failure shows a message
  box "Failed to get LFS locks file list\n" followed by git's error output, and the list shows
  the error as its empty text. The JSON is an array. Each object with an empty `id` is skipped.
  The path comes from `path` (a git path) and the owner from `owner.name`. Empty output is an
  empty list. The `/path` of the command does not filter the locks.
- **F5** (`PreTranslateMessage`): starts a load unless one is running.
- **Unlock** (`OnBnClickedUnLock`): returns while a load runs. It collects the checked rows and
  runs `LFSSetLockedProgressCommand(false, <Force is checked>)` in a modal progress dialog. Then
  it reloads. There is no confirmation.
- **The context menu** (`AppendLocksMenuItems`): with the lock column shown, "LFS Lock" appears
  only when no selected row is locked, and "LFS Unlock" only when every selected row is locked.
  With the column hidden, both appear. Commit, Add, Revert and the other file-list dialogs do
  not show the lock column by default, so they show both entries. The menu's action runs the same
  progress command without force, then reloads the list.
- **The progress command** (`LFSSetLockedProgressCommand::Run`): runs
  `git lfs lock|unlock [--force] -- <path>` once per path, in order. A failed path is reported
  as an error and the next path still runs. Cancel stops after the current path. The window
  ends with one line, "Finished!" and the result. After the run:
  - an unlock with any error adds the post-command button "Force unlock"
    (`IDS_PROGS_LFS_FORCEUNLOCK`). It starts `/command:lfsunlock /force` with every path of the
    run in a path file.
  - a lock with no error opens the Pull dialog at once: `/command:pull /path:<working tree>`.
- **Command line** (`LFSCommands.cpp`): `lfsunlock` reads `/force`. `lfslock` does not, because
  `git lfs lock` has no `--force`. `lfslocks` opens the dialog. Both lock commands return failure
  when an error occurred.
- **No message box** asks whether to force an unlock of another user's lock. The two ways to
  force are the "Force" check box and the "Force unlock" button.

## Design

### 1. Reading the locks: `crates/koopagit-core/src/lfs.rs`

A new core module, with no GUI dependency:

```rust
pub struct LfsLock { pub id: String, pub path: String, pub owner: String }

/// Parses the output of `git lfs locks --json`.
pub fn parse_locks(json: &str) -> Result<Vec<LfsLock>, String>;

/// Runs `git lfs locks --json` in `git`'s working tree and parses it.
pub fn read_locks(git: &Git) -> Result<Vec<LfsLock>, String>;
```

- `parse_locks` follows `ParserFromLFSLocks`. Output that is empty or only white space is an
  empty list. Otherwise the text must be a JSON array of objects. An object whose `id` is empty
  or missing is skipped. `path` is kept as git gives it: repository-relative, with `/`. A missing
  `owner` or `owner.name` gives an empty owner. Text that is not valid JSON, or not an array,
  is an `Err` with serde_json's message. Upstream crashes on a missing field; KoopaGit does not.
- `read_locks` runs `git lfs locks --json` with `Git::output`. A non-zero exit is an `Err` that
  holds git's standard error (or standard output when standard error is empty), trimmed.
- The parser uses `serde_json::Value`. `serde_json = "1"` is added to
  `crates/koopagit-core/Cargo.toml`. It is already in `Cargo.lock` (1.0.154, through other
  crates), so only the `koopagit-core` entry of `Cargo.lock` changes. The build commits that
  change, so `--locked` keeps working.

### 2. One job for lock and unlock

`ProgressJob` (`crates/koopagit-dialogs/src/progress.rs`) gets two fields. Every existing
construction sets them to `false` and `None` and behaves as today.

- `keep_going: bool`. When true, `run_commands` runs every command even after one fails. It
  still prints each command line and git's output. It does not print the per-command
  "Success (… ms @ …)" or "git did not exit cleanly …" line. After the last command it prints
  one line: `Success (<ms> ms @ <time>)` when every command exited with 0, otherwise
  `Fail: <k> of <n> commands did not exit cleanly (<ms> ms @ <time>)`. The time is
  `format::now_hms()`, as today. The job succeeds only when every command succeeded. An Abort
  still stops before the next command, and the job is then failed.
- `launch_on_success: Option<Invocation>`. When the job succeeds and was not aborted, this
  invocation is started with `spawn_launcher` on the UI thread as soon as the job ends, while
  the progress window stays open. It runs before the window can close on its own
  (`close_on_end`).

`listops::lfs_lock(lock, paths)` becomes `listops::lfs_lock(lock, force, paths)`. With `force`
and `lock == false` each command is `lfs unlock --force -- <path>`. `force` is ignored for a
lock. It still builds one command per path.

A new dialogs module, `crates/koopagit-dialogs/src/lfs.rs`, builds the job that all three
callers use:

```rust
pub fn lock_job(git: Git, title: String, workdir: &Path, lock: bool, force: bool,
                rels: &[String], close_on_end: CloseOnEnd) -> ProgressJob
```

- `commands` is `listops::lfs_lock(lock, force, rels)`, with `keep_going: true`.
- For an unlock it adds `PostAction::on_failure("Force unlock", …)`. The invocation is
  `lfsunlock` with the switch `force` and every path of `rels`, joined to `workdir`. This
  holds for a forced unlock too, as upstream.
- For a lock, `launch_on_success` is `pull` with the path `workdir`.

The three callers:

- `/command:lfslock` and `/command:lfsunlock` (`misc::lfs`) use `lock_job` with the window
  title `ctx.window_title("LFS Lock" | "LFS Unlock")`. `lfsunlock` passes
  `ctx.invocation.has("force")`, and `lfslock` passes `false`. They return 0 when the job
  succeeded and 1 otherwise. Today `misc::lfs` builds `lfs lock <path>` without `--`. This
  change fixes that too.
- The file list's "LFS Lock" and "LFS Unlock" (`filelist_actions.rs`, `A::LfsLock | A::LfsUnlock`)
  use `lock_job` with `force = false`, and start it with `progress::start` as today. The list
  reloads when the job ends.
- The LFS Locks dialog's Unlock button (section 3).

### 3. The dialog: `LfsLocksDialog`

A new Slint component `LfsLocksDialog` in `crates/koopagit-ui/ui/files.slint`, exported from
`dialogs.slint`, and its code in `crates/koopagit-dialogs/src/lfs.rs` as `pub fn locks(ctx)`.
`koopagit-proc` routes `("lfslocks", Some(ctx))` to it, and `misc::lfs_locks` is removed.

**Window.** Title `ctx.window_title("LFS Locks")`. Size and position are saved under the window
name `LFSLocksDlg` with the shared window helper. Preferred size 640×440, minimum 420×280, as
`FileListDialog`.

**Controls,** top to bottom, left to right:

- The shared `FileList` (`list-id: 0`, `menu-enabled: true`, `checkable: true`,
  `show-numstat: false`, `status-header: "LFS Lock Owner"`). Each row shows the lock's path, its
  extension and its owner in the third column. Rows use the normal colour (kind 0). They are in
  the order git returns them.
- "Select/deselect all" check box (access key `a`): checks or unchecks every row.
- "Force" check box (access key `f`): unchecked when the dialog opens. It is not saved.
- "Unlock" button (access key `u`): enabled while at least one row is checked, no load runs and
  no unlock job runs.
- "Cancel" button: closes the dialog. Escape and the title-bar close do the same.

**Loading.** The dialog uses `LatestWorker` (as `workingtree.rs`). The worker opens the
repository and checks `Repo::state().uses_lfs`, the same check the file-list menu uses.

- When the repository does not use LFS, it runs nothing, and the list is empty.
- Otherwise it calls `lfs::read_locks(&repo.git())`.

While a load runs, `FileList.busy` is true ("Please wait..."), and "Select/deselect all",
"Force" and "Unlock" are disabled. When it ends, the rows are replaced, every row is unchecked,
and "Select/deselect all" is unchecked.

- An empty result shows "File list is empty" in the list.
- A failed read shows the empty list with the error as its text:
  `Failed to get LFS locks file list` followed by a new line and git's message. A message box
  with the same text and the caption "KoopaGit" opens too, as upstream.

The dialog loads once when it opens.

**F5** reloads, unless a load or an unlock job runs.

**Unlock** collects the checked rows' paths, in list order. It starts
`lock_job(…, lock: false, force: <Force is checked>, …)` with `progress::start`, titled
`<dialog title> - LFS Unlock`. Then it disables Unlock and F5 until the job ends, and reloads.
There is no confirmation. Ctrl+Enter and Enter do not press Unlock: upstream has no default
button here.

**The list's keys and menu.** These come from the shared file list (spec-keyboard §1.1):

- Space toggles the check marks of the selected rows.
- Ctrl+A selects all rows. Ctrl+C copies the selected paths.
- Enter runs `/command:diff` on each selected row's working-tree file (`set_on_activate`).
- Double-click does nothing, as upstream.

The context menu uses `PopMask::LFS_LOCKS_DLG`. Its "LFS Unlock" runs on the selected rows,
without force, and the dialog then reloads (the host's `refresh`).

### 4. The menu reads the dialog's lock list

`FileListMenu` (`filelist_actions.rs`) gets one method:

```rust
/// Paths (repository-relative) known to be LFS-locked; `None` when the list
/// has no lock column.
pub fn set_lfs_locks(&self, locked: Option<HashSet<String>>);
```

`row_info` fills `RowInfo::lfs_locked` with `Some(locked.contains(&item.entry.path))` when a set
is stored, and with `None` otherwise, as today. The LFS Locks dialog stores the set of the loaded
lock paths after each load, before `after_rebuild()`. Every row there is locked, so the menu
offers only "LFS Unlock" (spec-menus §1.4 row 22).

The other file-list dialogs store no set. They keep offering both entries, as upstream does with
its lock column hidden, which is its default there. The pending Submodules/file-list item can
fill their rows with `lfs::read_locks` and `set_lfs_locks`, so both items use one reader.

Each row's `Item` holds a `StatusEntry` with only `path` set. The menu then treats the row as a
tracked, changed file and never as a conflict, so the LFS entries are not hidden.

### 5. Command line

`crates/koopagit-proc/src/cli.rs`: `lfsunlock` gets the option
`switch("force", "force", "Pass --force to git lfs unlock (unlock another user's lock)")`.
`lfslock` gets no `force`, as upstream. `lfslocks` is unchanged.

### 6. Divergences

Rows are added to `docs/divergences.md`, under "File list context menu":

| Area | TortoiseGit | KoopaGit | Reason |
|---|---|---|---|
| LFS lock and unlock result | Every path runs. The final line reads "Success" even when a path failed, and the failures are shown as errors. | Every path runs. The final line reads `Fail: <k> of <n> commands did not exit cleanly` when a path failed, and the job counts as failed. | The result line should agree with the errors above it. |
| LFS Locks dialog | Three-state "Select/deselect all", a "Help" button, and a column chooser with "File name", "Size" and "Last modified". | A two-state check box, no "Help" button and the three fixed columns Path, Extension and LFS Lock Owner. | The other KoopaGit file-list dialogs work the same way. Slint's `CheckBox` has two states. |

## How the build checks it

- `koopagit-core` unit tests for `parse_locks`:
  - the output of git-lfs with two locks (`id`, `path`, `owner.name`, `locked_at`)
  - `[]`, empty output and white space only
  - an entry with an empty `id`, which is skipped
  - a missing `owner`, which gives an empty owner
  - text that is not JSON, and a JSON object that is not an array, which are both `Err`
- A `listops` test: `lfs_lock(false, true, …)` gives `lfs unlock --force -- x`, and
  `lfs_lock(true, true, …)` gives `lfs lock -- x`.
- A `progress` test with `keep_going`: a job whose second of three commands fails runs all
  three. It prints one final line that starts with `Fail: 1 of 3`, and it returns failure. A job
  where every command succeeds prints one `Success (` line.
- An `lfs::lock_job` test:
  - an unlock has a `Failure` post action "Force unlock", whose invocation is `lfsunlock` with
    `force` and the joined paths
  - a lock has `launch_on_success` set to `pull` on the working tree
  - both set `keep_going`
- A `FileListMenu` test: with `set_lfs_locks(Some({"a.bin"}))` and the mask `LFS_LOCKS_DLG` in a
  repository that uses LFS, the menu of the row `a.bin` holds only "LFS Unlock". With no set
  stored, it holds both entries.
- A `cli` test: `koopagit lfsunlock --force x` and `/command:lfsunlock /force /path:x` both give
  an invocation with `force`.
- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` pass on the
  workspace.

## Out of scope

- The lock column in the Commit, Add, Revert and other file-list dialogs. That belongs to the
  Submodules/file-list item, which can use `lfs::read_locks` and `set_lfs_locks`.
- Showing the lock id or the lock date. Upstream shows neither.
- Locking or unlocking several paths in one `git lfs` call.

## To-dos

None.

## Decisions

### Decision 1: Which options take `/force`?

- **Only `lfsunlock`.** As upstream's `LFSUnlockCommand`. `git lfs lock` has no `--force`.
- **`lfslock` and `lfsunlock`.** As the issue's wording. `lfslock` would have to ignore it, or
  pass a flag that git-lfs refuses.

**Recommended:** only `lfsunlock`.
**Chosen:** only `lfsunlock`.
**Why:** upstream reads `/force` only for unlock, and a forced lock does not exist in git-lfs.

### Decision 2: How is the force choice offered when an unlock fails?

- **As upstream: the "Force" check box and a "Force unlock" post-command button.** The button
  starts `/command:lfsunlock /force` with the same paths.
- **A message box that asks to force after a failed unlock.** The issue guessed this from
  memory.

**Recommended:** as upstream.
**Chosen:** as upstream.
**Why:** upstream has no such message box. The progress window already has post-command
buttons (`PostAction::on_failure`), so the button costs nothing new.

### Decision 3: How do several paths run as one job?

- **One `git lfs` command per path in one progress job, with a `keep_going` mode and one
  result line.** As upstream's loop.
- **One `git lfs lock|unlock -- <p1> <p2> …` call.** Fewer processes, but git-lfs before 3.x
  takes only one path.
- **Keep today's job, which stops at the first failure.** One failed path would skip the rest.

**Recommended:** one command per path with `keep_going`.
**Chosen:** one command per path with `keep_going`.
**Why:** it matches upstream, works with the git-lfs of current Linux distributions, and still
shows one result.

### Decision 4: Does a successful lock open the Pull dialog?

- **Yes, as upstream.** `launch_on_success` starts `/command:pull` on the working tree.
- **No.** Fewer windows, but a divergence to record.

**Recommended:** yes.
**Chosen:** yes.
**Why:** CLAUDE.md makes upstream the spec. A locked file should be up to date before it is
edited, which is why upstream pulls.

### Decision 5: How is `git lfs locks --json` parsed?

- **`serde_json::Value` in a new core module.** serde_json is already in `Cargo.lock`.
- **A small JSON reader written for this.** No new dependency for the core crate, but more code
  to test.

**Recommended:** `serde_json::Value`.
**Chosen:** `serde_json::Value`.
**Why:** it is the standard parser, it is already built for the workspace, and the core crate
stays free of GUI and OS dependencies.

### Decision 6: How does the file-list menu learn the lock state?

- **A stored set of locked paths on `FileListMenu` (`set_lfs_locks`).** `None` means "no lock
  column", so both entries show, as today.
- **A lock field on `Item` or `StatusEntry`.** Every dialog that builds items would have to set
  it.

**Recommended:** a stored set on `FileListMenu`.
**Chosen:** a stored set on `FileListMenu`.
**Why:** only the dialog that reads locks changes. The pending Submodules/file-list item can
call the same method from its dialogs.

### Decision 7: Where does the dialog's window live?

- **A new `LfsLocksDialog` component beside `FileListDialog`.** It reuses `FileList`, with
  "LFS Lock Owner" as the third column's header.
- **`FileListDialog` with more properties.** It has OK, a stats label and Ctrl+Enter, which this
  dialog does not have.

**Recommended:** a new component.
**Chosen:** a new component.
**Why:** the controls differ from Add, Revert and Resolve, and `FileList` already provides the
list, its menu, its keys and its busy text.
