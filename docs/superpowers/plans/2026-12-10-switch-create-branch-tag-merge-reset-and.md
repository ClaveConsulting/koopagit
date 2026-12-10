# Task plan: Switch, Create Branch/Tag, Merge, Reset and Stash follow-ups (#88)

**Goal**: the branch dialogs offer the post-command buttons, prompts and remembered answers that
upstream's `PerformSwitch`, `CreateBranchTag`, `Merge`, `GitReset`, `StashSave` and `StashPop`
offer, and the launcher knows `/command:stashlist` and loops Push and Pull over several roots.

**Spec**: `docs/superpowers/specs/2026-12-10-switch-create-branch-tag-merge-reset-and-design.md`

## Drift

- The commit-message history key is built inline in `commit.rs` (`format!(r"History\commit{}", ..)`),
  not by a function. Part 4 asks for one shared function: it is added in `commit.rs` and both
  dialogs call it.
- `progress::start` takes `impl FnOnce(bool)`. Part 1 needs the callback to run after each rerun,
  so it becomes `impl Fn(bool)`, stored as `Rc<dyn Fn(bool)>`. Every current caller already passes
  a closure that can run more than once.
- The spec counts 33 `ProgressJob { .. }` literals; the tree has about that many, including the
  integration tests. Every one gets `end: EndRules::default()`.
- The Switch and Branch/Tag notice bars are `error: true` today. While a Continue / Abort question
  shows, the bar is drawn as a question (not an error), as the Stash dialog's bar is.

## Global constraints

- Product name "KoopaGit" in captions; settings keys keep upstream names:
  `MergeConflictsNeedsCommit`, `NoStashIncludeUntrackedWarning`, `StashPopShowChanges`,
  `StashPopShowConflictChanges`, `NewBranchSwitchTo`, `MaxHistoryItems`.
- Texts verbatim from the spec: "Has merge conflict"; `IDS_B_SAMETAGNAMEEXISTS`;
  `IDS_T_SAMEBRANCHNAMEEXISTS`; `IDS_NEED_TO_RESOLVE_CONFLICTS_HINT` (paragraphs joined by `\n\n`);
  "Do you want to see changes?"; "Do not show again"; "Command not implemented".
- Access keys: "Checkout with &merge", "Stash &Pop", "Stash &Apply", "SVN &DCommit"; bisect labels
  have none.
- Remembered Stash Pop answer: DWORD 6 is Yes, 7 is No; any other value asks.
- Every rule that decides a button, a prompt or a remembered answer is a pure, unit-tested function.
- Verification: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D
  warnings`, `cargo test --workspace --locked`.

## File list

- `crates/koopagit-dialogs/src/progress.rs`: `When`, `Check`, `Facts`, `shows`, `ends_ok`,
  `EndRules`, `EndNotice`, `PostAction::job` / `rerun`, `run_ended`, `Ended`, new captions.
- `crates/koopagit-dialogs/src/msgbox.rs`: `ask_async_with_check`.
- Every file with a `ProgressJob { .. }` literal (src and tests): adds `end: EndRules::default()`.
- `crates/koopagit-dialogs/src/refs.rs`: `switch_job`, `tag_clash`, `clash_text`,
  `switch_to_new_branch`, `merge_job`, `opens_abort`, `remembered_answer`, `see_changes_key`, and
  the dialog wiring that uses them.
- `crates/koopagit-ui/ui/refs.slint`: notice buttons on Switch and Branch/Tag; the check box
  pass-through on Stash.
- `crates/koopagit-ui/ui/msgbox.slint`: `NoticeBar` gains `check-text` and `checked`.
- `crates/koopagit-dialogs/src/commit.rs`: the shared commit-message history key function.
- `crates/koopagit-dialogs/src/reset.rs`: `reset_job` with Retry and the bisect buttons.
- `crates/koopagit-proc/src/main.rs`: `stashlist`, `branch`/`tag` as `WorkingTreeOrBare`,
  `roots_to_run` and the Push/Pull loop.
- `docs/divergences.md`: the two rows from the spec's Divergences section.

## Tasks

### Task 1: the progress dialog's end rules

Deliverable: post-command buttons can depend on the repository after git ends, a success can
turn into a failure, a notice box can show at the end, buttons can start a new job or rerun this
one, and callers can learn whether the window was closed without a button.
Spec: Part 1 (all of it). Files: `progress.rs`, `msgbox.rs`, every `ProgressJob` literal.
Interfaces: `When::{SuccessIf, FailureIf}(Check)`; `Check::{OnBranch, Conflicts, RefChanged {
name, before }, Bisecting}` with `Check::eval(&Git) -> bool`; `Facts` and
`shows(&When, ok, text, &Facts) -> bool`; `ends_ok(ok, fail_if) -> bool`; `EndRules { fail_if,
notice }`, `EndNotice { when, text, hide_key }`; `PostAction::job(label, when, ProgressJob)`,
`PostAction::rerun(label, when)`; `run_ended(job) -> Result<Ended, PlatformError>` with `Ended
{ ok, output, closed }`; `start(job, impl Fn(bool))`; `msgbox::ask_async_with_check(title, text,
buttons, default, check, on_answer(Option<usize>, bool))`.
Tests: `shows` for every variant, `ends_ok`, captions, `EndRules::default()`; the four checks
against a temp repository.

### Task 2: Switch

Deliverable: Switch offers "Checkout with merge", reports "Has merge conflict", offers Pull only
on a branch, reruns on Retry, and asks Continue / Abort on a tag name clash.
Spec: Goal 1-4, Part 2. Files: `refs.rs`, `refs.slint`.
Interfaces: `SwitchFacts { workdir, title, submodules, close_on_end }`,
`switch_job(&SwitchFacts, &SwitchOptions) -> ProgressJob`, `tag_clash(Option<&str>, bool) -> bool`,
`SAME_TAG_NAME` text constant (reused by task 3).
Tests: `switch_job` button sets and the merge follow-up job; `tag_clash`; a `--merge` checkout
that exits 0 with conflicts gives `ends_ok == false`.

### Task 3: Create Branch / Create Tag

Deliverable: OK asks Continue / Abort when the name exists in the other namespace; a bare
repository opens the dialog with "Switch to new branch" off and disabled.
Spec: Goal 5-6, Part 3, the launcher's `Needs` change from Part 3, the name-clash divergence.
Files: `refs.rs`, `refs.slint`, `main.rs`, `docs/divergences.md`.
Interfaces: `clash_text(is_tag) -> &'static str`, `switch_to_new_branch(bare, setting) -> (bool,
bool)`.
Tests: `clash_text`, `switch_to_new_branch`, `branch` and `tag` are `WorkingTreeOrBare`.

### Task 4: Merge

Deliverable: the conflict notice with "Do not show again", Resolve / Commit only on conflicts,
SVN DCommit in git-svn repositories, Abort Merge after a close with conflicts, and the merge
message in the commit-message history.
Spec: Goal 7-10, Part 4. Files: `refs.rs`, `commit.rs`.
Interfaces: `MergeFacts { workdir, title, git_svn, local_branch, close_on_end }`,
`merge_job(&MergeFacts, &MergeOptions) -> ProgressJob`, `opens_abort(closed, conflicts) -> bool`,
`commit::history_key(workdir) -> String`, `merge_history_message(message, squash) -> Option<&str>`.
Tests: `merge_job` button sets and its notice; `opens_abort`; the history message rule.

### Task 5: Reset

Deliverable: Retry after a failed reset, and the four bisect buttons after a reset while
bisecting; the Log's refresh runs after each Retry.
Spec: Goal 11, Part 5. Files: `reset.rs`.
Interfaces: `reset_job(workdir, kind, rev, submodules) -> ProgressJob`.
Tests: `reset_job` buttons for soft, mixed and hard, with and without submodules.

### Task 6: Stash

Deliverable: the include-untracked warning can be hidden, Stash Pop / Apply show only when
`refs/stash` changed, and Stash Pop remembers its "see changes?" answer.
Spec: Goal 13-14, Part 6, the include-untracked divergence note. Files: `refs.rs`,
`refs.slint`, `msgbox.slint`, `docs/divergences.md`.
Interfaces: `remembered_answer(u32) -> Option<bool>`, `see_changes_key(bool) -> &'static str`,
`stash_save_buttons(ctx-free inputs) -> Vec<PostAction>`.
Tests: `remembered_answer`, `see_changes_key`, the stash buttons' `RefChanged` condition.

### Task 7: the launcher

Deliverable: `/command:stashlist` shows "Command not implemented" then About; Push and Pull run
once per working-tree root when several paths are given.
Spec: Goal 12 and 15, Part 7, the Push/Pull divergence. Files: `main.rs`, `docs/divergences.md`.
Interfaces: `roots_to_run(&[PathBuf], impl Fn(&Path) -> Option<PathBuf>) -> (Vec<PathBuf>, bool)`.
Tests: `roots_to_run` with two roots, a root and a sub-folder, and one path; `stashlist` in
`COMMANDS` with `Needs::Nothing`.

## Spec coverage

Part 1: task 1. Part 2: task 2. Part 3: task 3. Part 4: task 4. Part 5: task 5. Part 6: task 6.
Part 7: task 7 (with the `Needs` change in task 3). Divergences: tasks 3, 6 and 7. How the build
checks it: each task's tests. To-dos: none.
