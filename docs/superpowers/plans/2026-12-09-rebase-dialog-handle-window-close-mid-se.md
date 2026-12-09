# Rebase dialog: close mid-sequence, sequencer off the UI thread, commit list off the UI thread

**Goal:** the Rebase / Cherry-pick dialog runs every git command for the sequence and the commit
list on worker threads, and closing it mid-sequence asks, then aborts, so the repository is never
stranded without the user being told.

**Spec:** `docs/superpowers/specs/2026-12-09-rebase-dialog-handle-window-close-mid-se-design.md`

## Drift

- The title-bar close button already calls `abort()` (`on_close_requested` was added by #22), so
  the close path only needs the new `close_step` decision, as the spec assumes.
- The Start job recomputes the fast-forward / up-to-date condition on the worker, as `start` does
  today, instead of reusing the condition of the stored list. Both are computed for the same key,
  because Start is disabled while a newer key is pending.
- `start` reads the steps from `State::steps`, the displayed copy of the stored list's steps that
  holds the user's action and order edits. The stored list keeps the key and the condition that
  `choose_status` needs.
- The abort-failed state is the notice itself: `close_step`'s `abort_failed` is "the Retry /
  Close anyway notice shows". Any new notice (or a new job) clears it, so a later stop asks again.

## Global constraints

- Question text: "Are you sure you want to abort the rebase process?" with "Yes" / "No", in the
  notice bar, the same words in cherry-pick mode.
- Status lines: `Applying <i>/<n>: <short hash> <subject>`, "Aborting...", "Aborting after the
  current step...", "Loading the commit list...".
- Failed abort notice: "Aborting failed: `<error>`" / "The repository is still in the middle of the
  rebase. `<branch>` has not been restored, and HEAD is at `<short hash>`." (cherry-pick: "The
  repository is still in the middle of the cherry-pick. HEAD is at `<short hash>`."), then, with a
  stash held, "Your local changes are stashed. Close anyway keeps them in the stash list."
  Buttons "Retry" and "Close anyway".
- The window never hides while a worker owns the sequencer.
- No git command runs on the UI thread for the sequence, the hook, the stash check or the list.
- Every change ends with `cargo fmt --all --check`, `cargo clippy --workspace --all-targets
  --locked -- -D warnings` and `cargo test --workspace --locked`.

## File list

- `crates/koopagit-core/src/rebase.rs`: the `between` callback, `Progress::Interrupted`,
  `next_index()`, engine tests.
- `crates/koopagit-dialogs/src/rebase.rs`: the Running stage, `Job` / `Driven` / `drive`, the Start
  job, progress snapshots, `CloseStep` / `close_step`, the confirm and abort-failed notices, the
  list worker with `ListKey` / `Listed` / `choose_status` / `current_list`, dialog tests.
- `crates/koopagit-ui/ui/rebase.slint`: `abort-enabled` property, `onto-changed()` callback.
- `docs/divergences.md`: the Rebase dialog row.

## Tasks

### Task 1: the engine's stop between steps

Deliverable: `Sequencer::run`, `continue_with` and `skip_current` take a `between` callback that
can stop the replay between two steps, returning `Progress::Interrupted`.

Spec: Part 1 (Stopping between steps, Engine tests).

Files: `crates/koopagit-core/src/rebase.rs`; `crates/koopagit-dialogs/src/rebase.rs` (callers
pass `&mut |_| true`).

Interfaces: `run(&mut self, repo: &Repo, between: &mut dyn FnMut(&Sequencer) -> bool)`, the same
extra parameter last on `continue_with` and `skip_current`; `Progress::Interrupted`;
`pub fn next_index(&self) -> usize`.

### Task 2: the dialog's worker jobs, closing and aborting

Deliverable: Start, Continue, Skip and Abort run on one worker thread each while the dialog is in
the new Running stage, the list and progress bar advance per step, and Abort / Escape / the
title-bar close button ask, then abort, with Retry / Close anyway after a failed abort.

Spec: Part 2 (A new stage: Running; One worker per command; Progress while running; Closing and
aborting; the dialog tests `close_while_stopped_asks_then_restores_the_repository`,
`close_step_rules`, `abort_flag_stops_a_run_and_aborts`, `report_is_called_per_step`);
Divergences.

Files: `crates/koopagit-dialogs/src/rebase.rs`, `crates/koopagit-ui/ui/rebase.slint`,
`docs/divergences.md`.

Interfaces: `enum Job { Run, Continue(Option<String>), Skip, Abort }`; `enum Driven` (Finished,
FinishFailed, Stopped, Failed, Aborted, AbortFailed with the error and the short HEAD);
`fn drive(workdir, seq, job, abort: &AtomicBool, report: &mut dyn FnMut(&Sequencer)) -> Driven`;
`fn start_job(input, abort, report) -> StartDone`; `enum CloseStep` and
`fn close_step(stage, aborting, abort_failed) -> CloseStep`; `fn abort_failed_text(...)`. Worker
results reach the UI through `upgrade_in_event_loop` and a thread-local weak handle to the dialog's
`Ui`.

### Task 3: the commit list off the UI thread

Deliverable: the commit list and its condition are computed by a `LatestWorker<ListKey>`, stale
lists are dropped, and the Onto check box and field only recompute the status line.

Spec: Part 2 (The commit list off the UI thread; the dialog tests `stale_list_is_not_applied`,
`onto_text_changes_only_the_status`).

Files: `crates/koopagit-dialogs/src/rebase.rs`, `crates/koopagit-ui/ui/rebase.slint`.

Interfaces: `struct ListKey`, `struct Listed`, `fn choose_status(&Listed, onto: bool) ->
(String, bool)`, `fn current_list(&ListKey, Listed) -> Option<Listed>`; the Slint callback
`onto-changed()`.

## Spec coverage

- Goal 1, What TortoiseGit does, Closing and aborting, Decisions 1, 2, 5, 6: Task 2.
- Goal 2, Part 1, Decision 4: Task 1. Running stage, workers, progress, Decision 3: Task 2.
- Goal 3, The commit list off the UI thread, Decision 7: Task 3.
- Dialog tests and Decision 8: Tasks 2 and 3. Divergences: Task 2.
- The by-hand check of a 200-commit rebase needs a display; it is noted in the outcome.
