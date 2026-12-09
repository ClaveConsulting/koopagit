# Progress dialogs: progress bar, Action/Path list, list menu, AutoCloseGitProgress everywhere

**Goal:** KoopaGit's two progress windows behave like TortoiseGit's `CProgressDlg` and
`CGitProgressDlg`: one shared auto-close decision, a label and bar driven by git's progress
lines, and an `Action | Path` list window with upstream's menu for Add, Revert and Resolve.

**Spec:** `docs/superpowers/specs/2026-12-09-progress-dialog-progress-bar-action-path-design.md`

## Drift

- The spec's table of callers matches the tree at `f665b85`, including `worktree.rs:178`,
  `subadd.rs:157`, `extras.rs:64`, `reflog.rs` / `logactions.rs` `git_job`, `refbrowse.rs:1084`
  and the follow-up window in `progress.rs`. No drift there.
- `fileops::revert` skips Unversioned and Ignored entries: no command touches them. The Revert
  dialog reads the status without unversioned files, so such an entry never reaches it. Built
  to: `revert_steps` gives such an entry no row, since no command line completes it.
- `refs::run_job` reads the setting by its literal name, not through `keys::`. It moves to
  `default_close_on_end()` as the spec says.

## Global constraints

- Close mode: `/closeonend:N` beats `AutoCloseGitProgress`; 1 is IfNoOptions, 2 is IfNoErrors,
  any other value is Manual. Never close on failure.
- Forced modes stay: Pull with rebase, the fast-forward Merge after fetch, ReCommit, Commit &
  Push, the push after commit, `refbrowse.rs` `job`, `revgraph.rs`, `filelist_actions.rs`.
- Progress line: label is the text before the last `:`, percent the digits right before the
  first `%`, capped at 100, ignored when 0. Lines from `push_line` are not parsed.
- End label: `Success`, `git did not exit cleanly (exit code N)`, or `Failed` when git never ran.
- List rows: `Command | Add` / `Command | Revert`, `Added` / `Reverted` / `Resolved` /
  `Skipped | <path>`, `Error | <line>`, `Error | User cancelled`,
  `Finished! | Success (N ms @ hh:mm:ss)` or `Fail (...)`.
- List title: `window_title(<title path>, "<name> Finished!")` or `"<name> Failed!"`.
- Info text: `The operation failed.` on failure; Resolve's success text is
  `You need commit your change after resolve conflict`.
- Resolve dialog note: `Reminder: Commit your change after resolve`.
- Ctrl+C / Ctrl+Insert copy `<action>: <path>\r\n` per selected row; the menu's
  "Copy to clipboard" joins paths with `\r\n`, end trimmed.
- Menu titles: `Show log`, `Open`, `Open with...`, `Explore to`, `Copy to clipboard`.
- Window memory name: `GitProgressListDlg`.
- The command lines Add, Revert and Resolve run do not change.

## File list

- `crates/koopagit-core/src/launcher.rs`: `CloseOnEnd::choose` and `CloseOnEnd::closes`.
- `crates/koopagit-core/src/fileops.rs`: `ReportedStep`, `add_steps`, `resolve_steps`,
  `revert_steps`; `add`, `resolve`, `revert` return their args.
- `crates/koopagit-proc/src/main.rs`: records `/closeonend` once before `dispatch`.
- `crates/koopagit-dialogs/src/progress.rs`: the command-line static, `default_close_on_end`,
  `closes` at the end of a job, the label and bar, `run_post_action`.
- `crates/koopagit-dialogs/src/output.rs`: `LineProgress`, `parse_progress`, the buffer's
  `progress`.
- `crates/koopagit-ui/ui/progress.slint`: `current-line`, `percent`, label and bar; no
  `status-text`.
- Callers that move to `default_close_on_end()`: `push.rs`, `pullfetch.rs`, `clone.rs`,
  `reset.rs`, `refs.rs`, `commit.rs`, `misc.rs`, `export.rs`, `worktree.rs`, `subadd.rs`,
  `extras.rs`, `reflog.rs`, `logactions.rs`, `refbrowse.rs`.
- `crates/koopagit-ui/ui/listprogress.slint` (new), `dialogs.slint`: the list window.
- `crates/koopagit-dialogs/src/listprogress.rs` (new): `ListJob`, `run`, `start`, `copy_rows`,
  `copy_paths`.
- `crates/koopagit-dialogs/src/menus/progresslist.rs` (new), `menus/mod.rs`: the list menu.
- `crates/koopagit-dialogs/src/osopen.rs`, `filelist_actions.rs`: `open_with` moves to
  `osopen.rs`.
- `crates/koopagit-dialogs/src/window.rs`: `names::LIST_PROGRESS`.
- `crates/koopagit-dialogs/src/fileops.rs`: Add, Revert and Resolve use the list window;
  `split_resolve`; `ListSpec::note`.
- `crates/koopagit-dialogs/tests/list_progress.rs` (new): headless Add and Resolve.
- `docs/spec/spec-menus.md`, `docs/divergences.md`: the notes of spec §5.

## Tasks

### Task 1: the shared auto-close decision

Every progress window that does not force a mode reads one decision from `/closeonend:N` and
`AutoCloseGitProgress`. Implements spec Design §1 and Decisions 1 and 2. Files: `launcher.rs`,
`progress.rs`, `koopagit-proc/src/main.rs` and every caller in the spec's table. Produces
`CloseOnEnd::choose(Option<CloseOnEnd>, u32) -> CloseOnEnd`,
`CloseOnEnd::closes(self, ok: bool, has_post_actions: bool) -> bool`,
`progress::set_command_line_close_on_end(Option<CloseOnEnd>)` and
`progress::default_close_on_end() -> CloseOnEnd`. Unit tests: the `choose` and `closes` tables.

### Task 2: the git command window's label and progress bar

The git command window shows the current progress label and a bar above the output, and the
result in that label at the end. Implements spec Design §2 and Decision 3. Files: `output.rs`,
`progress.rs`, `progress.slint`. Produces `output::LineProgress { label, percent }`,
`output::parse_progress(&str) -> Option<LineProgress>` and
`OutputBuffer::progress(&self) -> Option<(String, Option<u32>)>`; `run_commands` returns
`(bool, String)` with the failure text. Tests: the parser cases and the buffer case of spec
Tests; `keyboard_remote.rs` still passes.

### Task 3: per-path steps for Add, Revert and Resolve

Core builds each command line together with the paths whose row it completes. Implements the
"What runs" part of spec Design §3 and Decision 4. Files: core `fileops.rs`. Produces
`ReportedStep { args: Vec<String>, done: Vec<String> }`, `add_steps(&[String])`,
`resolve_steps(&[String])` and `revert_steps(&[StatusEntry])`, each returning
`Vec<ReportedStep>`. Tests: the core `fileops.rs` cases of spec Tests.

### Task 4: the Action/Path list window

A new list window runs a `ListJob` with per-path rows, a bar, Cancel, post-command buttons, the
list menu and copy keys. Implements spec Design §3 ("Window", "Module", "Cancel", "Selection,
menu and copy", "Window memory") and Decisions 7 and 9. Files: `listprogress.slint`,
`dialogs.slint`, `listprogress.rs`, `menus/progresslist.rs`, `menus/mod.rs`, `osopen.rs`,
`filelist_actions.rs`, `progress.rs` (`run_post_action`), `window.rs`, `lib.rs`. Produces
`listprogress::{RowAction, ListJob, run, start, copy_rows, copy_paths}`,
`menus::progresslist::{ProgressListAction, ProgressRow, menu}`, `osopen::open_with` and
`progress::run_post_action(&PostAction, &Git)`. Tests: `copy_rows`, `copy_paths`, the menu
cases, and the headless Add case in `tests/list_progress.rs`, which builds a `ListJob` directly.

### Task 5: Add, Revert and Resolve use the list window

Add, Revert and Resolve run in the list window, and Resolve shows its reminder and reports
`Skipped` paths. Implements spec Design §4 and §5 (docs) and Decisions 5, 6 and 8. Files:
dialogs `fileops.rs`, `tests/list_progress.rs` (the Resolve case), `docs/spec/spec-menus.md`,
`docs/divergences.md`. Produces `fileops::split_resolve(&[String], &[String]) ->
(Vec<String>, Vec<String>)`. Tests: `split_resolve`, and the headless Resolve case.

## Spec coverage

- Goal 1, Design §2: Task 2. Goal 2, Design §3: Tasks 3 and 4. Goal 3, menu and copy: Task 4.
- Goal 4, Design §1: Task 1. Goal 5, Design §4: Task 5. Design §5 docs: Task 5.
- What does not change: Sync's Log tab is untouched; Task 5 only moves Add, Revert, Resolve.
- To-dos: none.
