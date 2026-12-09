# Rebase: Continue after a failed pick or conflicted merge loses changes; failed autostash is ignored

Issue: #22

## Goal

The rebase / cherry-pick engine and the Rebase dialog never lose work without telling the user:

1. Continue after a step that failed without conflicts re-applies that step. It no longer records
   an empty commit in its place.
2. Continue after a conflicted re-created merge ("Preserve merges") makes a merge commit with
   both parents.
3. When `rebase.autostash=true` and `git stash` fails, the rebase does not start. The error is
   shown and nothing is checked out.
4. A stash made before the rebase is never left behind silently. Closing the dialog restores it
   (or asks, as TortoiseGit does), and a failed `git stash pop` is always reported, including a
   failure to start git.

Each case has a regression test that fails on the code before the fix.

Out of scope: moving the replay off the UI thread (a separate item), and the existing
`--allow-empty` on a resolved conflict that ends up empty (TortoiseGit asks there; KoopaGit
commits it, as today).

## What TortoiseGit does

Read from `src/TortoiseProc/RebaseDlg.cpp` on TortoiseGit `master`.

- **A pick fails without conflicts** (`CRebaseDlg::DoRebase`). When git's output contains
  `commit --allow-empty` (the pick became empty), it asks Commit / Skip / Cancel, and Commit runs
  `git commit --allow-empty -C <commit>`. Any other failure, such as "untracked working tree files
  would be overwritten", asks Skip / Retry / Cancel. Retry runs the same `git cherry-pick` again.
- **Continue after conflicts** (`OnBnClickedContinue`, stage `Conclict`) runs
  `git commit --allow-empty-message -C <commit>`. It never deletes `MERGE_HEAD`, so a re-created
  merge keeps both parents.
- **Stash before start** (`CheckRebaseCondition`). A dirty tree is stashed with `git stash`,
  without asking when `rebase.autostash` is set (rebase mode only). When `git stash` fails, it
  shows git's output and returns: nothing else runs. The pre-rebase hook runs after the stash. When
  the hook fails and the user chooses not to proceed, the dialog stays open and the stash stays.
- **Restoring the stash** (`CheckRestoreStash`, called when the dialog closes from any stage and
  when the rebase is done). With `rebase.autostash` it pops without asking. Otherwise it asks
  "Do you want to stash pop now?" (Yes / No). No leaves the stash in the stash list.
- `OnCancel` (Escape and the title-bar close button) is the same as the Abort button.

## Part 1: the engine (`crates/koopagit-core/src/rebase.rs`)

### Continue after a failed step

`Sequencer` remembers whether its current stop is a `Stop::Failed` (a private `bool`, set in
`apply` where it returns `Stop::Failed`, cleared when the step settles, is skipped or is re-run).

`continue_with` on a failed stop first checks whether anything of the step was applied:

- `CHERRY_PICK_HEAD` does not exist in the git directory,
- `MERGE_HEAD` does not exist in the git directory, and
- the index equals `HEAD` (`git diff --cached --quiet HEAD --` exits 0).

When all three hold, nothing was applied. `continue_with` clears the owed commit and the failed
flag and calls `run`, which applies the same step again from the start. This is TortoiseGit's
Retry. When the cause is still there, the step stops with `Stop::Failed` again, and the user can
fix it and continue, skip or abort.

When any of the three does not hold, something was applied (or git itself stopped in the middle
of the pick, as it does when a pick becomes empty). `continue_with` settles the step as today.
For a pick that became empty, `CHERRY_PICK_HEAD` exists and the index equals `HEAD`, so Continue
commits the empty commit. This is TortoiseGit's Commit choice. Skip stays the other choice.

The unmerged-files check at the top of `continue_with` stays first, for every stop.

Conflict and Edit stops do not use this check. A squash or edit step is applied with
`--no-commit`, which writes no `CHERRY_PICK_HEAD`. So an Edit stop the user reverted, or a
squash conflict resolved to `HEAD`'s content, would look like "nothing applied" and would be
re-applied against the user's intent.

### Merge state is kept on Continue

`quit_cherry_pick` today also deletes `MERGE_HEAD`, `MERGE_MSG` and `MERGE_MODE`. It is split in
two:

- `quit_cherry_pick` only runs `git cherry-pick --quit` when `CHERRY_PICK_HEAD` exists.
- `clear_merge_state` deletes `MERGE_HEAD`, `MERGE_MSG` and `MERGE_MODE`.

`continue_with` calls only `quit_cherry_pick`. With `MERGE_HEAD` still present, the `git commit`
in `settle` makes a merge commit with both parents, as the successful (no-conflict) merge path
already does. The commit message still comes from `-F`, which wins over `MERGE_MSG`.

`skip_current` and `abort` call both, as they do today.

### Engine tests (in `rebase.rs`'s test module)

- **`continue_after_failed_pick_reapplies_it`.** From `setup()`: start a plain Pick/Pick/Pick
  rebase onto `main` (`Sequencer::start` checks out `main`, which has no `t2.txt`). Then write an
  untracked `t2.txt` with the content `"local\n"`, and run. It stops with
  `Stop::Failed { index: 1, .. }`, because the pick would overwrite the untracked file. Delete
  `t2.txt`, then
  `continue_with(None)` returns `Progress::Finished`. After `finish`, `main..topic` is
  `["t1", "t2", "t3"]`, `t2.txt` holds `"2\n"`, and `git show --stat topic~1` lists `t2.txt`.
  Before the fix the commit `t2` is empty and `t2.txt` is missing.
- **`failed_pick_fails_again_until_fixed`.** Same start. `continue_with(None)` without deleting
  the file leaves `t2.txt` holding `"local\n"` and returns `Stop::Failed { index: 1, .. }` again, and `HEAD` is still the replayed `t1`.
- **`continue_after_conflicted_merge_keeps_both_parents`.** From `setup()`: branch `side` from
  `topic~1` adds `m.txt` as `"side\n"`, and `topic` gets a commit that adds `m.txt` as
  `"topic\n"`. Merge `side` into `topic` with `--no-ff`, resolve `m.txt` to
  `"merged\n"`, and commit. Rebase onto `main` with `preserve_merges`. The run stops with
  `Stop::Conflict` at the merge step. Write `m.txt`, `git add` it, and `continue_with(None)`
  returns `Progress::Finished`. After `finish`, `topic` has two parents and `m.txt` holds
  `"merged\n"`. Before the fix it has one parent.
- The existing tests (`conflict_then_continue_and_abort`, `edit_stops_and_continues_with_new_message`,
  `preserve_merges_recreates_merge` and the rest) keep passing unchanged.

## Part 2: the Rebase dialog (`crates/koopagit-dialogs/src/rebase.rs`)

### Stashing before the start

A free function does the stash, so a test can reach it:

```rust
/// `git stash` in `workdir`; Err holds git's output, or the error that kept git from starting.
fn stash(workdir: &Path) -> Result<(), String>
```

It runs `git stash` with `Git::output` and returns `Err` when git fails to start or exits
non-zero. Both stash paths use it: the `rebase.autostash` path in `start` and the "Stash" button
of the "working tree is not clean" notice.

The autostash path in `start` becomes:

- `Ok`: `stashed = Stashed::Auto`, and the start goes on as today.
- `Err(text)`: show `text` in the notice bar as an error and return. `stashed` stays
  `Stashed::No`. The hook, the fast-forward and `Sequencer::start` do not run, so nothing is
  checked out.

The decision in `start` that comes before the hook moves into one function the test can call:

```rust
enum StashGate { Go(Stashed), Ask, Failed(String) }
fn stash_gate(repo: &Repo, cherry_pick: bool, stashed: Stashed) -> StashGate
```

`Go(Stashed::No)` for a clean tree (or when a stash is already held, with the held value),
`Go(Stashed::Auto)` after a successful autostash, `Ask` when the user must be asked, and
`Failed` when the autostash failed. `start` acts on the result.

### When the start stops after a stash

`start` can stop after the stash in three places: the pre-rebase hook fails, the fast-forward
fails, or `Sequencer::start` returns an error. In each, the dialog stays open at the Choose stage
and keeps the stash, as TortoiseGit does, so the user can fix the cause and click Start again
(which does not stash a second time). The text shown in the notice bar gets one more line when a
stash is held:

> Your local changes are stashed. They are restored when you close this dialog.

For the failed hook, the line is added to the "Hook script failed" notice. When the user then
clicks "Abort" in that notice, the status line shows the same sentence, because the notice
closes.

### Restoring the stash when the dialog closes

Every way of closing the dialog goes through `abort()`: the Abort / Close button, Escape (already
the case), and now also the title-bar close button. `run` adds
`dlg.window().on_close_requested(...)` that invokes `abort` and returns
`CloseRequestResponse::KeepWindowShown`, as `commit.rs` does. `abort()` hides the window itself
when it is done.

`abort()` works at every stage. At the Stopped stage it first aborts the sequencer as today
(and stays open with the error when that fails). Then, at every stage, it restores a held stash
before hiding the window, following TortoiseGit's `CheckRestoreStash`:

- `Stashed::Auto`: pop without asking.
- `Stashed::Asked`: ask in the notice bar "Do you want to stash pop now?" with "Yes" and "No"
  (a new pending answer). Yes pops; No leaves the stash in the stash list. Both then close.
- `Stashed::No`: close.

A pure function names the step, so it is testable:

```rust
enum CloseStash { Close, PopThenClose, AskThenClose }
fn close_stash(stashed: Stashed) -> CloseStash
```

At the Finished stage the stash was already handled by `finished()` (popped, or asked with the
existing "Do you want to stash pop now?" notice), and `stashed` is `Stashed::No` after it. When
the user closes without answering that notice, `stashed` is still `Stashed::Asked`, so the close
asks again. Nothing is left behind silently.

Today `abort()` pops at the Stopped stage for both `Auto` and `Asked` without asking. That
changes to the rule above.

### Reporting a failed stash pop

A free function does the pop:

```rust
/// `git stash pop` in `workdir`; Err holds git's output, or the error that kept git from starting.
fn stash_pop(workdir: &Path) -> Result<(), String>
```

`Ui::stash_pop` uses it and sets `stashed = Stashed::No` either way (git keeps the stash in the
list when the pop fails). On `Err` it shows the text in the notice bar as an error, followed by
"The stash is kept in the stash list." Today a failure to start git is ignored. On `Err` during a
close, the window stays open so the user can read the error, and the next close closes it.

### Dialog tests (in the dialog's test module)

- **`autostash_failure_stops_the_start`.** A temp repo with two commits, a modified tracked file,
  `rebase.autostash=true`, and a `.git/index.lock` file so that `git stash` fails. `stash_gate`
  returns `StashGate::Failed(_)`. The file still holds its change, `HEAD` is unchanged, and
  `git stash list` is empty. Before the fix the start treated this as clean and went on.
- **`stash_pop_reports_a_git_that_cannot_start`.** `stash_pop` on a path that does not exist
  returns `Err`. Before the fix this error was dropped.
- **`stash_pop_reports_a_conflict`.** Stash a change to a file, commit another change to the same
  line, then `stash_pop` returns `Err` and `git stash list` still has one entry.
- **`close_restores_the_stash`.** `close_stash(Stashed::Auto) == PopThenClose`,
  `close_stash(Stashed::Asked) == AskThenClose`, `close_stash(Stashed::No) == Close`.

## Divergences

`docs/divergences.md`, the Rebase dialog row in "Reflog, refs, rebase and viewer menus": add that
a step that fails without conflicts stops with a status line instead of TortoiseGit's
Skip / Retry / Cancel (or Commit / Skip / Cancel for an empty pick) message box. Continue is Retry
(or Commit for an empty pick), Skip is Skip, and Abort is Cancel. Also add that the question
"Do you want to stash pop now?" on close is asked in the notice bar, not in a message box.

## How the build checks it

- Each new test fails on the code before the fix (run once against `main` before the change, or
  reason it from the code where a function is new), and passes after it.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and
  `cargo test --workspace --locked` pass.

## To-dos

None.

## Decisions

### Decision 1: How does Continue after a failed step decide to re-apply it?

- **Check the repository: re-apply when no `CHERRY_PICK_HEAD`, no `MERGE_HEAD` and the index
  equals `HEAD`.** Works for every failure git can report, and an empty pick (which leaves
  `CHERRY_PICK_HEAD`) still commits on Continue.
- **Match the error text, as TortoiseGit does** (`commit --allow-empty` in the output means an
  empty pick, anything else means retry). Depends on git's English messages, which change with
  the locale and the git version.
- **Always re-apply after a failed stop.** An empty pick would then fail on every Continue, and
  the user's own fix (for example a manual `git cherry-pick -n`) would be thrown away.

**Recommended:** check the repository.
**Chosen:** check the repository.
**Why:** it reads git's state rather than its wording, and it gives the same two outcomes as
TortoiseGit's two message boxes (Retry, and Commit for an empty pick).

### Decision 2: Does the "nothing applied" check run for conflict and edit stops too?

- **Failed stops only.** A private flag on `Sequencer` remembers the stop kind.
- **Every stop.** No flag, but `--no-commit` steps (squash, edit) write no `CHERRY_PICK_HEAD`, so a
  reverted edit or a squash conflict resolved to `HEAD` would be applied again.

**Recommended:** failed stops only.
**Chosen:** failed stops only.
**Why:** the other stops have work the user did on purpose, and re-applying it would undo that.

### Decision 3: Keep `--allow-empty` when settling a step?

- **Keep it.** After Decision 1, a failed step only settles when git left `CHERRY_PICK_HEAD` or
  the index differs from `HEAD`. An empty result then means an empty pick, and Continue commits it
  as TortoiseGit's Commit button does.
- **Drop it for failed steps, as the issue suggests.** Continue on an empty pick then fails with
  "nothing to commit", and the user can only Skip, where TortoiseGit offers Commit.

**Recommended:** keep it.
**Chosen:** keep it.
**Why:** the re-apply check already stops the lost-changes case, and keeping the flag keeps
TortoiseGit's Commit choice for empty picks.

### Decision 4: When the start stops after a stash, pop at once or keep the stash?

- **Keep the stash until the dialog closes, and say so.** As TortoiseGit does. The user can fix
  the hook or the error and click Start again without a second stash.
- **Pop at once.** The working tree is restored sooner, but a second Start stashes again, and a
  pop after a partial `checkout -f` can conflict.

**Recommended:** keep the stash and say so.
**Chosen:** keep the stash and say so.
**Why:** it matches TortoiseGit, and the added line in the notice means the stash is never
silent.

### Decision 5: On close with a stash the user agreed to, pop or ask?

- **Ask "Do you want to stash pop now?" (Yes / No), as TortoiseGit's `CheckRestoreStash` does.**
  Autostash still pops without asking.
- **Pop without asking, as KoopaGit's Abort does today.**

**Recommended:** ask.
**Chosen:** ask.
**Why:** TortoiseGit is the spec, and it is the same question `finished()` already asks.

### Decision 6: How are the dialog fixes tested?

- **Small free functions (`stash`, `stash_gate`, `stash_pop`, `close_stash`) with unit tests on
  temp repositories.** No window is needed.
- **A headless test that drives the Rebase dialog.** It would need a `Context` and a running
  event loop, which no rebase test has today, for logic that does not depend on the window.

**Recommended:** free functions with unit tests.
**Chosen:** free functions with unit tests.
**Why:** the faults are in the decisions, not in the drawing, and the functions keep the tests
fast and stable.
