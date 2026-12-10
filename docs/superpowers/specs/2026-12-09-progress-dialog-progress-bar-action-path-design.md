# Progress dialogs: progress bar, Action/Path list for Add/Revert/Resolve, list context menu, AutoCloseGitProgress everywhere

Issue: #84

## Goal

KoopaGit's progress windows behave like TortoiseGit's two progress dialogs
(`docs/spec/spec-dialogs.md` §1.5 and §2.12, `docs/spec/spec-settings-remote.md` §1.8,
`docs/spec/spec-menus.md` §5, `docs/spec/spec-keyboard.md` §1.3):

1. The git command window (`CProgressDlg`, `crates/koopagit-dialogs/src/progress.rs`) shows a
   current-line label and a progress bar. Both follow git's progress lines
   (`Receiving objects:  45% (450/1000)`). At the end the label shows the result and the bar is
   full.
2. Add, Revert and Resolve run in a new list window (`CGitProgressDlg`, `IDD_SVNPROGRESS`), not in
   the git command window. Each path gets one row in an `Action | Path` list (`Added`,
   `Reverted`, `Resolved`, `Skipped`). The title ends in `Finished!` or `Failed!`, and the last
   row gives the elapsed time.
3. That list has upstream's context menu (Show log, Open, Open with..., Explore to, Copy to
   clipboard), and Ctrl+A / Ctrl+C copy rows as `<action>: <path>`.
4. One shared function decides the auto-close mode from `/closeonend:N` and the
   `AutoCloseGitProgress` setting ("Autoclose Git.exe dialog"). Every progress window that does
   not force a mode, as upstream does, uses it. Today only three places read the setting.
5. The Resolve dialog shows "Reminder: Commit your change after resolve". Resolve reports paths
   that are not unmerged as `Skipped`.

The close-mode decision and the percentage parser have unit tests.

## Upstream behaviour this follows

Read in TortoiseGit master: `src/TortoiseProc/ProgressDlg.cpp`, `GitProgressDlg.cpp`,
`GitProgressList.cpp`, `SyncDlg.cpp`, `ProgressCommands/{Add,Revert,Resolve}ProgressCommand.cpp`
and `src/Resources/TortoiseProcENG.rc`.

**Close mode.** Both dialog constructors do the same:

```
int autoClose = CRegDWORD(L"Software\\TortoiseGit\\AutoCloseGitProgress", 0);
if (parser.HasKey(L"closeonend")) autoClose = parser.GetLongVal(L"closeonend");
switch (autoClose) { case 1: IF_NO_OPTIONS; case 2: IF_NO_ERRORS; default: AUTOCLOSE_NO; }
```

The command line is the process's own. A caller may then force a mode, for example
`CommitDlg.cpp:902` forces `AUTOCLOSE_IF_NO_ERRORS` for "ReCommit" and "Commit & Push".
`CGitProgressDlg::OnCmdEnd` closes when there were no errors and the mode is 2, or the mode is 1
and no post-command button is offered. `CProgressDlg` uses the same rule with git's exit status.

**Git command window.** `UpdateProgressFromLine` runs on each chunk of git output that ends a
line:

```
const int s1 = str.ReverseFind(L':');
const int s2 = str.Find(L'%');
if (s1 <= 0 || s2 <= 0) return;
currentWorkLabel->SetWindowTextW(str.Left(s1));
const int pos = ParsePercentage(str, s2);   // the digits right before the first '%'
if (pos > 0) progressctrl.SetPos(pos);
```

The bar is always visible, with a range of 0 to 100. At the end, `m_Progress.SetPos(100)` runs.
The label then shows `Success`, or `git did not exit cleanly (exit code %d)` with the bar in its
error state.

**List window.** The list window has the columns `Action` and `Path`, an info text, a progress
bar, OK and Cancel. Rows come from `ReportString(message, kind)`: the Action column holds the
kind and the Path column holds the message.

| Row | Action | Path | Colour |
|---|---|---|---|
| Command (`ReportCmd`) | `Command` | `Add` / `Revert` (Resolve has none) | Cmd |
| Path | `Added` / `Reverted` / `Resolved` / `Skipped` | the path | `Added` rows in the Added colour; others default |
| Error (`ReportError`) | `Error` | one row per line of the message | Conflict |
| End | `Finished!` | `Success (N ms @ <time>)` or `Fail (N ms @ <time>)` | success blue / failure red |

- The bar shows `items done / items total`. It is hidden when the job ends.
- The title becomes `<title> Finished!` or `<title> Failed!`.
- The info text is set when the job ends: `The operation failed.` on failure. After Resolve
  succeeds, it is `You need commit your change after resolve conflict`.
- A cancelled job reports `Error | User cancelled`.
- Resolve emits a `Skipped` row for each path without the unmerged flag. The other paths go
  through `add -f`, with a `Resolved` row each, and `&Commit...` is offered when it succeeds.
- Add and Revert emit their rows after the git call that handles the path.

**List context menu** (`GitProgressList.cpp:864-923`, `:1142-1199`). The menu opens only when the
job is not running and a row is selected. With exactly one row selected, whose action is Added,
Reverted or Resolved (or Checkout or LFS lock/unlock, which KoopaGit does not report), the menu
shows:

- "Show log" (`/command:log /path:<file>`)
- a separator
- "Open" and "Open with...", when the path is not a directory
- "Explore to"

Then comes a separator, when any of those were added, and "Copy to clipboard". That item copies
the Path column of the selected rows, joined by `\r\n`, with the end trimmed. Ctrl+C and
Ctrl+Insert copy each selected row as `"%s: %s  %s\r\n"` (action, path, and an empty third
column). Ctrl+A selects every row.

**Sync dialog.** `SyncDlg.cpp` creates two tabs labelled "Log": `m_ctrlCmdOut` (git CLI output,
with no context menu of its own) and `m_GitProgressList`. It shows the list only when
`g_Git.UsingLibGit2(CGit::GIT_CMD_FETCH)`. Pull, push and git CLI fetch always write to
`m_ctrlCmdOut`. KoopaGit runs fetch with the git CLI, so its Sync Log tab is upstream's
`m_ctrlCmdOut`, and the list menu never applies there (Decision 5).

## Design

### 1. One close-mode decision

**Core (`crates/koopagit-core/src/launcher.rs`)** gains two pure functions on `CloseOnEnd`:

- `CloseOnEnd::choose(command_line: Option<CloseOnEnd>, setting: u32) -> CloseOnEnd` returns
  the command-line value when there is one. Otherwise it returns
  `CloseOnEnd::from_value(i64::from(setting))`.
- `CloseOnEnd::closes(self, ok: bool, has_post_actions: bool) -> bool` returns `false` when
  `!ok`. Otherwise it returns `false` for `Manual`, `!has_post_actions` for `IfNoOptions` and
  `true` for `IfNoErrors`.

**Dialogs (`crates/koopagit-dialogs/src/progress.rs`)** gains:

- A process-wide `static COMMAND_LINE: OnceLock<Option<CloseOnEnd>>`, and
  `pub fn set_command_line_close_on_end(v: Option<CloseOnEnd>)`. It sets the static once and
  ignores later calls. `koopagit-proc`'s `main` calls it with `invocation.close_on_end()` before
  `dispatch`. This holds the value upstream reads from the process command line, so windows
  opened from inside long-lived dialogs see it too.
- `pub fn default_close_on_end() -> CloseOnEnd` returns `CloseOnEnd::choose(<the static, or None
  when unset>, Settings::load_default().dword(keys::AUTO_CLOSE_GIT_PROGRESS, 0))`. It reads the
  settings file each time a window is built, as upstream's constructor reads the registry, so a
  change in the Settings dialog applies to the next window.

The end of a job in `progress.rs` replaces its own `match job.close_on_end` with
`job.close_on_end.closes(ok, !actions.is_empty())`. The new list window uses the same call.

**Callers.** Each `close_on_end:` below becomes `progress::default_close_on_end()`:

| File | Window | Today |
|---|---|---|
| `push.rs` | Push | `Manual` |
| `pullfetch.rs` | Pull / Fetch without rebase | `Manual` (the rebase branch keeps `IfNoErrors`) |
| `clone.rs` | Clone | `Manual` |
| `reset.rs` | Reset | `Manual` |
| `refs.rs` | Switch/Checkout, Merge, Merge Abort (Reset), Stash Save | `unwrap_or_default()` |
| `refs.rs` | `run_job` | its own copy of the decision |
| `commit.rs` | plain Commit | `Manual` (ReCommit and Commit & Push keep `IfNoErrors`, `CommitDlg.cpp:902`) |
| `misc.rs` | `run_job` | its own copy |
| `export.rs` | `close_on_end` (removed) | its own copy |
| `worktree.rs` | New Worktree, Remove worktree, Prune worktrees | `unwrap_or_default()` / `Manual` |
| `subadd.rs` | Submodule Add | `unwrap_or_default()` |
| `extras.rs` | Daemon | `Manual` |
| `reflog.rs`, `logactions.rs` | `git_job` | `Manual` |
| `refbrowse.rs` | Delete remote tags | `Manual` |
| `progress.rs` | a post-command button's follow-up window | `Manual` |

The windows that force another mode today keep it: `pullfetch.rs` (Pull with rebase, the
fast-forward Merge in `rebase_after_fetch`), `commit.rs` (ReCommit, Commit & Push, the push after
commit), `refbrowse.rs` `job`, `revgraph.rs` and `filelist_actions.rs`. The tests that build a
`ProgressJob` keep their explicit `Manual`.

`ctx.invocation.close_on_end()` is no longer read outside `koopagit-proc`'s `main`. A grep for
`AutoCloseGitProgress` and `AUTO_CLOSE_GIT_PROGRESS` in `crates/koopagit-dialogs/src` then finds
only `progress.rs` and the settings pages.

### 2. Git command window: current line and progress bar

**Parser (`crates/koopagit-dialogs/src/output.rs`).** It is a pure function:

```rust
pub struct LineProgress { pub label: String, pub percent: Option<u32> }
pub fn parse_progress(line: &str) -> Option<LineProgress>
```

- `s1` is the byte index of the last `:`, and `s2` is the byte index of the first `%`. When
  either is missing or 0, the function returns `None`.
- `label` is `line[..s1]`, with trailing white space trimmed.
- `percent` is the run of ASCII digits that ends right before `s2`, parsed as a number and
  capped at 100. It is `None` when there are no digits or the value is 0, since upstream moves
  the bar only for a value above 0.

**Buffer.** `OutputBuffer` gains `progress: Option<LineProgress>`, holding the last label and the
last percentage (a later line without a percentage keeps the earlier one). When `push_str` ends a
line at a `\n` or a `\r`, it passes the text of that line to `parse_progress`. When the result is
`Some`, it stores it and sets `changed`. For a `\r`, this happens before the overwrite erases the
line. Lines from `push_line` (command lines, exit status) are not parsed. After truncation, the
label becomes `[Output truncated at about N KiB]`, as upstream does. `clear()` resets `progress`.
A new `progress(&self) -> Option<(String, Option<u32>)>` returns a copy.

The 100 ms timer reads `progress()` with the text whenever `take_changed()` returns text. It sets
`current-line` to the label and `percent` to the percentage when there is one.

**`progress.slint`:**

- New `in property <string> current-line` and `in property <int> percent` (0 to 100).
- A label (`Text`, one line, elided) and a bar sit above the output, in upstream's order: label,
  then bar, then log. The bar copies `rebase.slint`'s bar: a 6 px track and a fill whose width is
  `parent.width * root.percent / 100`. The fill uses `Theme.progress`, or `Theme.failure` when
  `failed` is set.
- `status-text` and its `Text` under the output are removed. The label takes over their job.

**The end of a job.** The final UI closure sets `percent` to 100. It sets `current-line` to
`Success`, or to the failure text: `git did not exit cleanly (exit code N)` for the failing
command's exit, or `Failed` when git never ran (a prepare error or spawn error). To do this,
`run_commands` returns the failure text with its `bool`. The label uses `Theme.failure` when
`failed` is set. An aborted job still hides the window, as #35 settled.

### 3. List window for Add, Revert and Resolve

**What runs.** A new core type in `crates/koopagit-core/src/fileops.rs`:

```rust
/// One git command line and the paths whose row it completes when it succeeds.
pub struct ReportedStep { pub args: Vec<String>, pub done: Vec<String> }
```

Three functions build steps with the same command lines, in the same order and with the same
chunking, as `add`, `revert` and `resolve` build today:

- `add_steps(paths)`: each `add -f -- <chunk>` reports its chunk.
- `resolve_steps(paths)`: the same, for the paths being resolved.
- `revert_steps(entries)`: each entry gets exactly one row, under its listed path (`e.path`). The
  row comes after the last command line that touches the entry:
  - Added or copied entries: after their `rm -f --cached` chunk.
  - Renamed entries: after the `checkout` chunk that holds their old path.
  - Deleted or missing entries: after the `add -f` chunk.
  - Any other entry: after its `checkout` chunk.
  - A renamed entry without an old path: after its `rm --ignore-unmatch` chunk.

`add`, `revert` and `resolve` stay. They return the `args` of these steps, so `resolve_using` and
the other callers keep working.

**Window (`crates/koopagit-ui/ui/listprogress.slint`, exported from `dialogs.slint` as
`ListProgressDialog`).**

- A list with the headers `Action` (fixed width, about 110 px) and `Path` (stretches). It is
  built like the Worktree List: `ListView`, `RowBackground`, `DynMenuArea`, and
  `row-clicked(int, bool, bool)` for click, Ctrl-click and Shift-click.
- Each row is `{ action, path, kind, selected }`. `kind` picks the text colour:
  - command: `Theme.muted`
  - added: `Theme.added`
  - error: `Theme.conflict`
  - success: `Theme.success`
  - failure: `Theme.failure`
  - plain: the default colour
- Under the list are the info text (one `Text`, shown when it is not empty) and the bar from §2
  (`Theme.progress`). The bar is visible only while `running`.
- The button row holds the post-command buttons (as in `progress.slint`, with the same access
  keys), then one button: "Cancel" while running (disabled once `aborting` is set), and "OK" as
  the primary button after.
- Keys (`DialogKeys`): Escape is Cancel while running and OK after. Enter presses OK after the
  job and does nothing while it runs. Ctrl+A, Ctrl+C and Ctrl+Insert work on the list (below).
  Up and Down move the selection through `ListSel`.
- The title is the job's title while running. At the end it becomes
  `window_title(<title path>, "<name> Finished!")` or `"<name> Failed!"`. For example,
  `/repo - Add Finished! - KoopaGit`.

**Module (`crates/koopagit-dialogs/src/listprogress.rs`).**

```rust
pub enum RowAction { Added, Reverted, Resolved }
pub struct ListJob {
    pub name: &'static str,          // "Add", "Revert", "Resolve"
    pub title_path: PathBuf,
    pub git: Git,
    pub command_row: bool,           // a "Command | <name>" row first (Add, Revert)
    pub action: RowAction,
    pub skipped: Vec<String>,        // "Skipped" rows, reported first
    pub steps: Vec<ReportedStep>,
    pub info_on_success: &'static str,
    pub post_actions: Vec<PostAction>,
    pub close_on_end: CloseOnEnd,
}
pub fn run(job: ListJob) -> Result<bool, slint::PlatformError>
pub fn start(job: ListJob, on_done: impl FnOnce(bool) + 'static) -> Result<ListProgressDialog, slint::PlatformError>
```

`run` blocks until the window closes, and never returns while git runs, as `progress::run` does
since #35. `start` shows the window without blocking and calls `on_done` on the UI thread when
the job has ended, as `progress::start` does. Both share one `start_inner`. The job thread:

1. Adds the `Command | <name>` row when `command_row` is set. Then it adds one `Skipped | <path>`
   row per skipped path.
2. Runs each step with a `gitrun::Runner` (one per job), collecting git's output for that step
   in a `String`.
   - On exit code 0, it adds one row per `done` path, with the action word `Added`, `Reverted`
     or `Resolved`.
   - On another exit, it adds one `Error` row per non-empty line of the output. With no output,
     the row says `git did not exit cleanly (exit code N)`. Then it stops.
   - A spawn failure adds `Error | <the error>` and stops.
   - When the runner was aborted, it adds `Error | User cancelled` and stops.
3. Ends with `Finished! | Success (N ms @ hh:mm:ss)` or `Finished! | Fail (N ms @ hh:mm:ss)`.
   The time is the whole job's, and `hh:mm:ss` comes from `format::now_hms()`.

The bar's total is the number of path rows the job will add: the skipped paths plus every `done`
path. It moves by one per row. The job adds rows to a shared `Vec` behind a `Mutex`, with a
`changed` flag. A 100 ms `slint::Timer` copies the rows into the model when the flag is set, as
the git command window does since #25. The final UI closure:

- stops the timer and sets the rows a last time
- sets the title and the info text: `The operation failed.` on failure, `info_on_success` on
  success
- offers the post-command buttons, filtered by `When` as in `progress.rs`. `FailureWith` looks in
  the joined error rows.
- hides the window when `close_on_end.closes(ok, !buttons.is_empty())`

A post-command button behaves as in `progress.rs`. It launches its command, or opens a git
command window for `git` and `prepare` buttons ("Add as Executable (+x)", "Add as Symlink"). Then
the list window closes. The shared code moves out of `progress.rs`'s closure into a
`pub(crate) fn run_post_action(&PostAction, &Git)`, so both windows use it.

**Cancel.** Cancel and Escape while running go through the same steps as `progress.rs`'s
`request_abort`: `confirm_abort` (the `ConfirmKillProcess` question), then `aborting` and
`runner.abort()`. The window stays open and shows the `User cancelled` row and the `Failed!`
title. The title-bar close while running aborts the same way and hides the window once the job
has ended. The title-bar close after the job closes the window.

**Selection, menu and copy.** The selection is a `ListSel`, and the menu goes through a
`MenuCache`, as the Worktree List does. While running, `menu-for` returns no entries, and a
click only selects. A new `crates/koopagit-dialogs/src/menus/progresslist.rs`:

```rust
menu_actions! { pub enum ProgressListAction { ShowLog = 1, Open = 2, OpenWith = 3, Explore = 4, Copy = 5 } }
pub struct ProgressRow { pub file_action: bool, pub is_dir: bool }
pub fn menu(running: bool, selected: &[ProgressRow]) -> Vec<Entry>
```

- When running, or with nothing selected, the menu is empty.
- With exactly one selected row whose `file_action` is set (Added, Reverted or Resolved), the
  menu starts with:
  - "Show log"
  - a separator
  - "Open" and "Open with...", unless `is_dir`
  - "Explore to"
  - a separator
- "Copy to clipboard" is always last.

The actions are:

- Show log: `spawn_launcher(Invocation::new("log").with_paths([workdir.join(path)]))`.
- Open: `osopen::open`.
- Open with...: the `open_with` that moves from `filelist_actions.rs` to `osopen.rs`.
- Explore to: `osopen::explore_to`.
- Copy to clipboard: `clipboard::copy` of the selected rows' paths joined by `"\r\n"`, with the
  end trimmed.

`is_dir` is read from the work tree when the menu opens.

Ctrl+C and Ctrl+Insert copy the selected rows. Each row becomes `"<action>: <path>\r\n"`, in row
order. Upstream's third column is always empty, so its two trailing spaces are dropped. With
nothing selected, nothing is copied. Ctrl+A selects every row. Two pure functions in
`listprogress.rs`, `copy_rows(&[(String, String)]) -> String` and
`copy_paths(&[String]) -> String`, build the text.

**Window memory.** `window::names` gains `LIST_PROGRESS: &str = "GitProgressListDlg"`.

### 4. Add, Revert and Resolve use the list window

In `crates/koopagit-dialogs/src/fileops.rs`:

- **Add.** Everything before the job stays as it is: the dialog, the file list and the
  post-command buttons. `run_job(ctx, "Add", fileops::add(&paths), post)` becomes
  `listprogress::run` with `name: "Add"`, `command_row: true`, `action: Added`,
  `steps: add_steps(&paths)` and `close_on_end: progress::default_close_on_end()`.
- **Revert.** The trash step stays before the job. Then: `name: "Revert"`, `command_row: true`,
  `action: Reverted`, `steps: revert_steps(&entries)`, no post-command buttons.
- **Resolve** (not `/silent`): `name: "Resolve"`, `command_row: false`, `action: Resolved`,
  `info_on_success: "You need commit your change after resolve conflict"`, the `Commit...` button
  on success, and the merge temp files removed after success, as today.
- **Resolve's skipped paths.** A pure function
  `split_resolve(requested: &[String], unmerged: &[String]) -> (Vec<String>, Vec<String>)`
  returns `(to_resolve, skipped)`:
  - A requested path that is itself unmerged is resolved.
  - A requested path that has unmerged files under it (`under`) is replaced by those files.
  - Any other requested path is skipped.

  Duplicates are removed, and the order of `requested` is kept. With the Resolve dialog, the
  requested paths are the checked rows. With `/noquestion` and no path, they are all unmerged
  files. With `/noquestion` and paths, they are those paths. Today the given paths go to
  `git add -f` as they are, so a folder adds every file in it. The unmerged list is read from
  `git status` just before the job starts. When nothing is left to resolve and nothing is
  skipped, Resolve returns as today (exit 1, no window).
- **The Resolve dialog's reminder.** `pick_files` gains a `note` field in `ListSpec`, which sets
  `note-text`. Resolve's is `Reminder: Commit your change after resolve`, and Add and Revert keep
  it empty.
- `/silent` Resolve is unchanged: no window. It uses the same `split_resolve`, and runs only the
  paths to resolve.

Add, Revert and Resolve no longer call `refs::run_job`. Clean up in `fileops.rs`, `svn.rs`,
`sendmail.rs` and `extras.rs` (drag-and-drop "copy and add") still call it, and it now uses
`default_close_on_end()` (§1).

### 5. Docs

- `docs/spec/spec-menus.md` §5: a note under the Sync table. The "Log" progress-list tab is
  used only for libgit2 fetch. The git CLI, which KoopaGit always uses, writes to the "Log"
  text tab, which has no menu.
- `docs/divergences.md`:
  - A row: `lfslock` and `lfsunlock` run in the git command window, not in the Action/Path list,
    so the list menu never offers "LFS Lock" / "LFS Unlock". Reason: this item moves only Add,
    Revert and Resolve.
  - A row: the list window's post-command buttons are separate buttons, as in the git command
    window, where upstream has a "Show &log..." menu button.
  - The existing "Progress post-command keys" row now covers both windows.

### What does not change

- Remove, Rename, Ignore, Clean up, LFS lock/unlock, Submodule update, the drag-and-drop
  "copy and add" (`extras.rs`) and the file-list menu's actions keep the git command window.
- The Sync dialog's Log tab, and the abort behaviour of the git command window (#35).
- The command lines that Add, Revert and Resolve run.

### Tests

- **Core, `launcher.rs`.**
  - `choose`: a command line beats the setting (`Some(Manual)` with setting 2 gives `Manual`);
    no command line with settings 0, 1, 2 and 3 gives `Manual`, `IfNoOptions`, `IfNoErrors` and
    `Manual`.
  - `closes`: the full table of mode × `ok` × `has_post_actions`.
- **Core, `fileops.rs`.**
  - `add_steps` and `resolve_steps` report every path once, in chunk order. Their `args` equal
    `add` and `resolve`.
  - `revert_steps` with an added, a renamed (with an old path), a deleted and a modified entry
    gives `args` equal to `revert`. Each listed path is reported exactly once: the added one on
    the `rm --cached` step, the renamed one under its new path on the `checkout` step, the
    deleted one on the `add` step, and the modified one on the `checkout` step.
- **Dialogs, `output.rs`.**
  - `parse_progress`:
    - `"Receiving objects:  45% (450/1000), 1.20 MiB | 2.00 MiB/s"` gives `Receiving objects`
      and 45.
    - `"remote: Counting objects: 100% (5/5), done."` gives `remote: Counting objects` and 100.
    - `"Resolving deltas:   0% (0/3)"` gives a label and no percentage.
    - A line without `:` or without `%`, and a line that starts with `%` or `:`, give `None`.
    - `"x: 250%"` gives 100.
  - `OutputBuffer`: after `"Receiving objects:  10% (1/10)\r"` then
    `"Receiving objects:  50% (5/10)\r"`, `progress()` is `Receiving objects` and 50, and
    `take_changed` returns text. `push_line("git fetch")` does not change it. `clear()` resets
    it.
- **Dialogs, `listprogress.rs`.**
  - `copy_rows` gives `"Added: a.txt\r\nSkipped: b\r\n"`.
  - `copy_paths` joins with `\r\n` and has no trailing line end.
- **Dialogs, `menus/progresslist.rs`.**
  - It is empty while running and with no selection.
  - One `Added` file row gives the titles `Show log`, `---`, `Open`, `Open with...`,
    `Explore to`, `---`, `Copy to clipboard`.
  - A directory row has no `Open` and no `Open with...`.
  - A `Skipped` row, or two rows, give only `Copy to clipboard`.
- **Dialogs, `fileops.rs`.** `split_resolve` with an unmerged file, a folder holding two
  unmerged files, a clean file and a duplicate.
- **Headless (`crates/koopagit-dialogs/tests/list_progress.rs`).** In a temporary repository
  with two new files, the test uses `listprogress::start`, since `run` blocks. After `on_done(true)`, the rows are `Command | Add`, `Added | a.txt`, `Added | b.txt` and a
  `Finished! | Success (...)` row. The title ends in `Add Finished! - KoopaGit`, and `git status`
  shows both files staged. A second case builds a repository with a merge conflict in `a.txt` and a clean
  `c.txt`. A Resolve job built with `split_resolve` shows `Skipped | c.txt` before
  `Resolved | a.txt`, and `a.txt` is no longer unmerged.
- **Keyboard (`keyboard_remote.rs`).** The existing progress tests still pass after the
  `status-text` removal.

## To-dos

None.

## Decisions

### Decision 1: Where does the close-mode decision live, and how do windows without a `Context` get `/closeonend`?

- **A pure `CloseOnEnd::choose` and `closes` in core, plus `progress::default_close_on_end()`
  that reads a process-wide copy of `/closeonend` and the settings file.** Every window gets the
  same answer, also those opened from the Log, Reflog or Worktree List.
- **A `Context::close_on_end()` method.** Covers the top-level commands, but windows built
  without a `Context` would need the value passed down through each dialog.

**Recommended:** the pure functions plus `default_close_on_end()`.
**Chosen:** the pure functions plus `default_close_on_end()`.
**Why:** upstream reads the process command line and the registry in the dialog's constructor,
so every progress window honours them. A process-wide copy does the same with no plumbing, and
the pure functions carry the unit tests that the issue asks for.

### Decision 2: Which windows keep a forced mode?

- **Only those that force a non-manual mode today** (Pull with rebase, ReCommit, Commit & Push,
  the push after commit, the Browse References, Revision Graph and file-list menu jobs). Every
  hard-coded `Manual` and every `unwrap_or_default()` moves to the shared function.
- **All windows use the shared function**, with no forced modes.

**Recommended:** keep the forced non-manual modes.
**Chosen:** keep the forced non-manual modes.
**Why:** upstream forces modes in places such as `CommitDlg.cpp:902`. A hard-coded `Manual` is
never an upstream override, since manual is what the setting gives by default.

### Decision 3: What does the git command window's label show?

- **Upstream's rule: the text before the last `:` of a line that has a `%`, then `Success` or
  the exit-code text at the end.** The status line under the output goes away.
- **The whole last line**, plus the old status line.

**Recommended:** upstream's rule.
**Chosen:** upstream's rule.
**Why:** it is `UpdateProgressFromLine` and the end handler, which TortoiseGit users see.
Keeping both labels would show the result twice.

### Decision 4: How does a git CLI run produce per-path rows?

- **Each command line reports the paths whose row it completes (`ReportedStep`)**, after it
  exits with 0. This is what upstream's `CMassiveGitTask` does for its CLI path.
- **Parse git's output for each path.** `git add` prints nothing per path, so this cannot work.

**Recommended:** `ReportedStep`.
**Chosen:** `ReportedStep`.
**Why:** it keeps the command lines that run today and gives one row per path, as upstream does.

### Decision 5: Does the Sync dialog's Log tab get the list menu?

- **No.** KoopaGit runs every Sync command with the git CLI. Upstream shows its progress list
  only for libgit2 fetch, and writes git CLI output to a text tab with no menu. `spec-menus.md`
  §5 gets a note.
- **Yes.** Add a menu with only "Copy to clipboard" to the text log.

**Recommended:** no.
**Chosen:** no.
**Why:** `SyncDlg.cpp` shows `m_GitProgressList` only when `UsingLibGit2(GIT_CMD_FETCH)`. Pull,
push and CLI fetch write to `m_ctrlCmdOut`, which has no context menu. A menu on the text log
would be an addition beyond TortoiseGit.

### Decision 6: Do LFS Lock and LFS Unlock move to the list window?

- **No.** Only Add, Revert and Resolve move, as the issue names them. The list menu has no LFS
  entries, because no row can have an LFS action. This is recorded in `docs/divergences.md`.
- **Yes.** Move `lfslock` and `lfsunlock` too, with their rows and menu entries.

**Recommended:** no.
**Chosen:** no.
**Why:** the issue limits the move to Add, Revert and Resolve. The LFS commands can move later,
and the menu then gains entries that have rows to show on.

### Decision 7: What do Cancel and the title-bar close do in the list window while git runs?

- **Cancel and Escape abort and keep the window open with `Error | User cancelled`. The
  title-bar close aborts and closes once git is reaped.** Both go through the
  `ConfirmKillProcess` question.
- **Every abort closes the window**, as the git command window does since #35.

**Recommended:** Cancel keeps the window open, and the title-bar close closes it.
**Chosen:** Cancel keeps the window open, and the title-bar close closes it.
**Why:** upstream's list reports `User cancelled` (`ReportUserCanceled`) and shows the result.
A title-bar close is a request to make the window go away, and it still never leaves git running.

### Decision 8: What does Resolve do with a folder given by `/noquestion /path:<folder>`?

- **Expand it to the unmerged files under it, and report `Skipped` when it holds none.**
- **Pass it to `git add -f` as today.** This stages every changed file in the folder, not only
  the conflicts.

**Recommended:** expand it.
**Chosen:** expand it.
**Why:** upstream resolves only paths with the unmerged flag and skips the rest. Expanding keeps
`/noquestion` useful for a folder without staging unrelated changes.

### Decision 9: Where do the line endings and the copy format come from?

- **Upstream's: `<action>: <path>` with `\r\n` for Ctrl+C, and paths joined by `\r\n` for the
  menu item.** The two trailing spaces of the empty third column are dropped.
- **The platform's line ending.**

**Recommended:** upstream's.
**Chosen:** upstream's.
**Why:** other KoopaGit copy actions (`refbrowse.rs`, `filediff.rs`) already use `\r\n`. The
trailing spaces come from an empty column that KoopaGit's list does not have.
