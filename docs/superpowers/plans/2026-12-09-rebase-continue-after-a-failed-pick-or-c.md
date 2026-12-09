# Plan: Rebase Continue loses changes, failed autostash is ignored (#22)

## Goal

The rebase / cherry-pick engine and the Rebase dialog never lose work without telling the user.

## Spec

`docs/superpowers/specs/2026-12-09-rebase-continue-after-a-failed-pick-or-c-design.md`. The plan
cites its sections and does not restate them.

## Drift

None found. `continue_with`, `apply`, `settle` and `quit_cherry_pick` in
`crates/koopagit-core/src/rebase.rs`, and `start`, `abort`, `stash_pop` and `notice_clicked` in
`crates/koopagit-dialogs/src/rebase.rs`, match the spec's description. The Rebase dialog's Slint
file is in `crates/koopagit-ui`; the build only needs it if `abort` or the close request needs a
new callback, which the spec does not require (`on_close_requested` calls `abort` directly).

## Global constraints

- Product name in user-visible text is "KoopaGit". Settings keys keep their upstream names.
- Match TortoiseGit's `CRebaseDlg` (spec section "What TortoiseGit does").
- Keep `--allow-empty` in `settle` (Decision 3).
- The "nothing applied" check runs for failed stops only (Decision 2).
- The replay stays on the UI thread (out of scope).
- Notice text added when a stash is held: "Your local changes are stashed. They are restored when you close this dialog."
- Failed pop text ends with "The stash is kept in the stash list."
- Every change ends with `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked` passing.

## File list

- `crates/koopagit-core/src/rebase.rs`: the failed-step flag, the re-apply check, the split of `quit_cherry_pick` and `clear_merge_state`, and three engine tests.
- `crates/koopagit-dialogs/src/rebase.rs`: `stash`, `stash_gate`, `stash_pop`, `close_stash`, the stash notice line, the close handling in `abort`, the title-bar close request, and four tests.
- `docs/divergences.md`: the Rebase dialog row gets the two new divergences (task 2).

## Tasks

### Task 1: Continue keeps changes and merges in the engine

Deliverable: Continue after a failed step re-applies the step when nothing was applied, and Continue after a conflicted re-created merge makes a merge commit with two parents.
Spec sections: "Part 1: the engine" (Continue after a failed step, Merge state is kept on Continue, Engine tests), Decisions 1 to 3.
Files: `crates/koopagit-core/src/rebase.rs`.
Produces: a private `failed` flag on `Sequencer`, and `clear_merge_state(repo)`. `quit_cherry_pick` no longer touches the merge files. `skip_current` and `abort` call both functions. No public interface changes.
Tests first: `continue_after_failed_pick_reapplies_it`, `failed_pick_fails_again_until_fixed`, `continue_after_conflicted_merge_keeps_both_parents`. Each is run against the old code and fails for the expected reason.

### Task 2: A failed autostash stops the start, and a held stash is never silent

Deliverable: the Rebase dialog does not start when `git stash` fails, keeps and announces a stash when the start stops after it, restores the stash on every kind of close, and reports a failed pop.
Spec sections: "Part 2: the Rebase dialog" (all four subsections, Dialog tests), Decisions 4 to 6.
Files: `crates/koopagit-dialogs/src/rebase.rs`, `docs/divergences.md` (the Rebase dialog row gets the two new divergences from the spec's "Divergences" section).
Produces: `fn stash(&Path) -> Result<(), String>`, `fn stash_pop(&Path) -> Result<(), String>`, `enum StashGate { Go(Stashed), Ask, Failed(String) }` with `fn stash_gate(&Repo, bool, Stashed) -> StashGate`, and `enum CloseStash { Close, PopThenClose, AskThenClose }` with `fn close_stash(Stashed) -> CloseStash`. A new pending answer `PopOnClose` for the close question. `Ui::abort` restores the stash at every stage. `run` adds `on_close_requested` that calls `abort` and keeps the window shown.
Tests first: `autostash_failure_stops_the_start`, `stash_pop_reports_a_git_that_cannot_start`, `stash_pop_reports_a_conflict`, `close_restores_the_stash`.

## Spec walk

- Goal items 1 and 2, Part 1: task 1.
- Goal items 3 and 4, Part 2, Divergences: task 2 (with the divergences edit).
- "How the build checks it": the verify command at the end, and the review.
- To-dos: none.
