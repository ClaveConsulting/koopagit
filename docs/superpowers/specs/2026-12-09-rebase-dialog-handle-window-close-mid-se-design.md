# Rebase dialog: handle window close mid-sequence, run the sequencer off the UI thread, refresh the list off the UI thread

Issue: #32

## Goal

The Rebase / Cherry-pick dialog stays responsive and never strands the repository:

1. Closing the dialog while a sequence is stopped (conflict, Edit step, failed step) or running
   asks first, then aborts. The window goes away only after the repository is back where it
   was, or after the user has been told exactly what is left behind.
2. The replay runs on a worker thread. The window repaints after every step: the progress bar,
   the list's current-step highlight and the output tab advance while a long rebase runs.
   Abort can be clicked while it runs and stops the replay between two steps. The pre-rebase
   hook, the stash check and the sequencer's abort also run off the UI thread.
3. Typing in the Onto field runs no git command. The commit list is computed on a worker
   thread, and a list computed for an older branch / upstream choice is never shown.

Out of scope: saving the sequence under `.git` to resume it in a later session (see
Decision 1), and a dialog process that is killed rather than closed.

## What TortoiseGit does

Read from `src/TortoiseProc/RebaseDlg.cpp` on TortoiseGit `master`.

- `OnCancel` (Escape and the title-bar close button) calls `OnBnClickedAbort`, the Abort button.
- **While the rebase thread runs** (`m_bThreadRunning`), Abort asks
  "Are you sure you want to abort the rebase process?" (`IDS_PROC_REBASE_ABORT`, Yes / No). Yes
  only sets `m_bAbort` and returns. The thread's loop is `while (!m_bAbort)`, so it stops
  between two commits; a `git cherry-pick` already running finishes. After the loop the thread
  posts the Abort button's click again. That second Abort skips the question (`m_bAbort` is set),
  resets the repository and closes the dialog.
- **Not running.** In the Choose stages, Abort closes without asking. In the other stages it asks
  the same question (the same string in cherry-pick mode), then resets the branch and HEAD with
  `git reset --hard` / `checkout -f`, each through `RunGitCmdRetryOrAbort` (a failed command
  offers Retry / Abort), and closes. Every path ends with `CleanUpRebaseActiveFolder` and
  `CheckRestoreStash`.
- **While the thread runs**, `SetControlEnable` disables Continue and the branch, upstream, Onto,
  option and list-editing controls. Abort is never disabled.
- **No resume.** `tgitrebase.active` is written as a lock and removed on close. Nothing reads it
  back to resume a sequence.

## Part 1: the engine (`crates/koopagit-core/src/rebase.rs`)

### Stopping between steps

`run`, `continue_with` and `skip_current` take one more parameter:

```rust
/// Called before each step. Returning `false` stops the run before that step.
between: &mut dyn FnMut(&Sequencer) -> bool,
```

`run` calls `between(self)` at the top of each loop turn, before `apply`. When it returns
`false`, `run` returns `Ok(Progress::Interrupted)` and applies nothing more. `continue_with`
and `skip_current` pass `between` on to the `run` they end with. `continue_with`'s Retry path
(a failed step that applied nothing) also goes through `run`, so the check comes before the
step is applied again.

`Progress` gets a third variant:

```rust
/// `between` asked to stop. The sequencer sits between two steps: nothing is owed,
/// `current()` is `None`, and `run` would go on with the next step.
Interrupted,
```

Between two steps the repository is in a clean state: `HEAD` is the last replayed commit,
nothing is owed, and git is not in the middle of a pick or merge. `abort` works from there as
from any stop, and so does a later `run`.

`between` sees the sequencer, so the caller can read `plan.steps` (states), `next_index()`
(a new public getter for `next`) and `log` to report progress.

The existing callers and tests pass `&mut |_| true`.

### Engine tests

- **`run_stops_between_steps_when_asked`.** From `setup()`, a Pick/Pick/Pick rebase onto
  `main`. `between` returns `false` on its second call. `run` returns `Progress::Interrupted`;
  step 0 is `Done`, steps 1 and 2 are `Pending`; `current()` is `None`;
  `git log -1 --format=%s HEAD` is `t1`; `CHERRY_PICK_HEAD` does not exist. Then
  `run(&repo, &mut |_| true)` returns `Finished`, and after `finish` `main..topic` is
  `["t1", "t2", "t3"]`.
- **`abort_after_interrupt_restores_the_branch`.** Same start, interrupted after step 0. `abort`
  then leaves `topic` at its old tip, `HEAD` attached to `topic` and `is_active` false.
- **`between_is_called_before_every_step`.** A Pick/Pick/Pick run with a `between` that records
  `next_index()` sees `[0, 1, 2]`.

## Part 2: the Rebase dialog (`crates/koopagit-dialogs/src/rebase.rs`)

### A new stage: Running

`Stage` gets `Running`, between `Choose` / `Stopped` and the next stop. While the dialog is
Running:

- a worker thread owns the `Sequencer`. `State::seq` is `None` on the UI thread; the worker
  hands the sequencer back with its result. So no `RefCell` borrow is held while git runs.
- the list, the option controls and the message box are not editable;
  Continue / Start is disabled; Skip is hidden; Abort stays enabled and reads "Abort".
- the status line reads `Applying <i>/<n>: <short hash> <subject>` for the step about to run.

### One worker per command

Every command that runs git for the sequence starts one `std::thread::spawn` and returns at
once. The thread reports back with `slint::Weak::upgrade_in_event_loop`, the pattern the
Apply Patch dialog uses. The commands are:

- **Start** (`Stage::Choose`): the stash gate (`stash_gate`, or `stash` when the user clicked
  "Stash" in the notice), then in rebase mode the pre-rebase hook (unless "Proceed anyway" was
  chosen), then the fast-forward, or `Sequencer::start` and `run`. The thread returns one of:
  ask to stash, autostash failed, hook failed (with its text), fast-forwarded, fast-forward
  failed, start failed, or a sequencer result (below). Each is handled on the UI thread exactly
  as `start` handles it today, with the same notices and the same `STASH_HELD` line.
  The dialog is Running for the whole Start job. The Start job checks the abort flag after the
  stash gate, after the hook and before the fast-forward or `Sequencer::start`. When the flag is
  set there, the job returns "cancelled before start" without touching the branch, and the UI
  goes on with the close (below): the stash is restored, then the window hides. After
  `Sequencer::start` the job calls `drive(Job::Run)`.
- **Continue** (`Stage::Stopped`): `continue_with` with the message read on the UI thread
  before the thread starts.
- **Skip** (`Stage::Stopped`): `skip_current`.
- **Abort** (`Stage::Stopped`, after the confirmation below): `Sequencer::abort`.

A sequencer result is the sequencer itself plus what happened at the end of the job:

- `Progress::Finished`, and the abort flag is not set: the worker also calls `finish`, so the
  branch is moved before the result reaches the UI. The UI calls `finished("Success")` or shows
  the `finish` error, as today.
- `Progress::Stopped(stop)`, and the abort flag is not set: the UI shows the stop, as today.
- The abort flag is set when the run returns, whatever it returned (`Interrupted`, a stop, an
  error, or `Finished` before `finish` ran): the worker calls `abort` before it returns. The UI then
  goes on with the close (below).
- `Err(e)`, and the abort flag is not set: the UI shows `Error: <e>` with Skip, as today.

The worker body is a free function, so tests can call it without a window:

```rust
enum Job { Run, Continue(Option<String>), Skip, Abort }

/// Runs `job` on `seq`; `report` is called before every step. Runs `finish` after a
/// finished run, and `abort` when `abort` is set when the run returns.
fn drive(
    workdir: &Path,
    seq: &mut Sequencer,
    job: Job,
    abort: &AtomicBool,
    report: &mut dyn FnMut(&Sequencer),
) -> Driven
```

`Driven` says which of the outcomes above happened and carries any error text.

### Progress while running

`report` (the `between` callback inside `drive`) sends a snapshot to the UI thread: the step
states, the index of the step about to run and the log so far. It then returns
`!abort.load(..)`. On the UI thread the snapshot:

- mirrors the step states into the list (newest first), with the step about to run shown as
  current (`state: 1`),
- sets the progress bar to done / total,
- sets the output tab to the log,
- sets the status line to `Applying <i>/<n>: ...`.

A snapshot that arrives after the job's own result (the dialog is no longer Running) is
dropped.

### Closing and aborting

`abort()` (the Abort / Close button, Escape and the title-bar close button, which already
calls it) decides with a pure function:

```rust
enum CloseStep {
    /// Choose or Finished stage: restore the stash (`close_stash`), then hide.
    Close,
    /// Stopped stage: ask "Are you sure you want to abort the rebase process?" (Yes / No).
    ConfirmAbort,
    /// Running stage: the same question; Yes sets the abort flag.
    ConfirmStop,
    /// An abort is already under way: do nothing.
    Wait,
    /// The last abort failed and the user was told: hide without touching the repository.
    CloseAnyway,
}
fn close_step(stage: Stage, aborting: bool, abort_failed: bool) -> CloseStep
```

The question "Are you sure you want to abort the rebase process?" is asked in the notice bar (a
new `Pending::ConfirmAbort`), with "Yes" and "No". Cherry-pick mode uses the same words, as
TortoiseGit does. Asking again while the question shows just shows it again. No closes the
notice and changes nothing. Yes:

- at Stopped: starts the Abort job. The status line reads "Aborting...", and Continue, Skip and
  Abort are disabled until the job returns.
- at Running: sets the abort flag. The status line reads "Aborting after the current step...",
  and Abort is disabled. The running job sees the flag before its next step, aborts and
  returns.

The run goes on while the question shows. When the job's result arrives first (a stop, or the
end), its display replaces the question, as any new notice does, and nothing is aborted. The
user clicks Abort again if they still want to.

When the abort succeeds, the dialog goes on as `abort()` does today after `seq.abort`: the
stash is restored by `close_stash` (pop, ask, or nothing), then the window hides.

When the abort fails, the window stays open at the Stopped stage with an error notice:

> Aborting failed: `<error>`
> The repository is still in the middle of the rebase. `<branch>` has not been restored, and
> HEAD is at `<short hash>`.

followed, when a stash is held, by "Your local changes are stashed. Close anyway keeps them in
the stash list." Its buttons are "Retry" (asks nothing and starts the Abort job again) and
"Close anyway" (hides the window, leaves the stash in the stash list and the repository as it
is). While this notice shows, the Abort button, Escape and the title-bar close button do the
same as "Close anyway": the user has been told. Retry clears this state. In cherry-pick mode the middle
sentence reads "The repository is still in the middle of the cherry-pick. HEAD is at
`<short hash>`."

The window never hides while a worker owns the sequencer. So the dialog process never exits
with a replay half done and nobody told.

### The commit list off the UI thread

Today every `refs-changed` (the Branch and Upstream combo boxes, the Onto check box, every
keystroke in the Onto field), Refresh and Swap runs `refresh_list`: a `git log` and two
ancestor checks, on the UI thread.

The list and the fast-forward / up-to-date condition depend on the branch, the upstream,
"Preserve merges" and "Force", and not on the Onto text. So the work splits in two:

```rust
#[derive(Clone, PartialEq, Eq)]
struct ListKey { branch: String, upstream: String, preserve_merges: bool, force: bool }

struct Listed { key: ListKey, steps: Vec<Step>, condition: Condition }

/// The status line and whether Start is enabled, from the last list and the Onto field.
fn choose_status(listed: &Listed, onto: bool) -> (String, bool)

/// `listed` when it belongs to `now`; `None` for a list computed for an older choice.
fn current_list(now: &ListKey, listed: Listed) -> Option<Listed>
```

- A `worker::LatestWorker<ListKey>` computes `Listed` (`rebase_steps` and `condition`). The UI
  thread submits a key when the branch, upstream, "Preserve merges" or "Force" changes, on
  Refresh, on Swap and when the dialog opens. Until the matching list arrives, the status line
  reads "Loading the commit list..." and Start is disabled.
- On arrival, `apply` checks the result with `current_list` against the key the controls show
  now, besides `LatestWorker`'s own check. A dropped result changes nothing.
- The Onto check box and the Onto field get their own callback, `onto-changed()`, in
  `crates/koopagit-ui/ui/rebase.slint`, in place of `refs-changed()`. The Alt+O access key,
  which toggles the check box today without any refresh, calls it too. `onto-changed` only
  calls `choose_status` with the stored list. No git command runs on a keystroke, so there is
  nothing to debounce.
- The Branch and Upstream combo boxes and the "Preserve merges" and "Force Rebase" check boxes
  keep `refs-changed()`, which now submits the new key to the worker.
- Cherry-pick mode has no refs to read. Its status stays as today, computed on the UI thread
  from the step count, with no git command.

`start` reads the steps from the stored `Listed`, which matches the controls, because Start is
disabled while a newer key is pending.

### Dialog tests

- **`close_while_stopped_asks_then_restores_the_repository`.** A repository built in the dialog's
  test module like the engine's `conflict_then_continue_and_abort` (t2 conflicts with `main`), with `rebase.autostash=true` and a modified tracked
  file. `stash_gate` stashes it (`Go(Stashed::Auto)`). `Sequencer::start` and
  `drive(Job::Run)` stop with a conflict. `close_step(Stage::Stopped, false, false)` is
  `ConfirmAbort`. `drive(Job::Abort)` succeeds; then `close_stash(Stashed::Auto)` is
  `PopThenClose` and `stash_pop` succeeds. After it: `topic` is at its old tip, `HEAD` is
  attached to `topic`, `tgitrebase.active` and `CHERRY_PICK_HEAD` do not exist, the modified
  file has its change back, and `git stash list` is empty.
- **`close_step_rules`.** `Choose` and `Finished` give `Close`; `Stopped` gives `ConfirmAbort`;
  `Running` gives `ConfirmStop`; `aborting` gives `Wait`; `abort_failed` gives `CloseAnyway`.
- **`abort_flag_stops_a_run_and_aborts`.** A Pick/Pick/Pick rebase. `drive(Job::Run)` with a
  `report` that sets the flag on its second call (so step 0 is applied and step 1 is not).
  `report` is called twice, `drive` reports an abort, `topic` is at its old tip, `HEAD` is
  attached to `topic` and `is_active` is false.
- **`report_is_called_per_step`.** `drive(Job::Run)` on a Pick/Pick/Pick rebase calls `report`
  three times and ends `Finished`, with `topic` moved.
- **`stale_list_is_not_applied`.** `current_list` returns `None` for a `Listed` whose key has
  another upstream than `now`, and `Some` for a matching key.
- **`onto_text_changes_only_the_status`.** `choose_status` for a `FastForward` list: without
  Onto it says "Fast-forward: ..." and enables Start; with Onto it says
  "<n> commit(s) will be rebased onto ..." and enables Start only when n > 0.

## Divergences

`docs/divergences.md`, the Rebase dialog row in "Reflog, refs, rebase and viewer menus": remove
"The replay runs on the UI thread." Add that the question before aborting a stopped or running
sequence is asked in the notice bar, not in a message box, and that a failed abort offers
Retry / Close anyway in the notice bar.

## How the build checks it

- Each new test fails on the code before the change, or is new because its function is new.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and
  `cargo test --workspace --locked` pass.
- By hand, when a display is available: a rebase of 200 commits shows the progress bar moving,
  and Abort during it stops, restores the branch and closes the dialog.

## To-dos

None.

## Decisions

### Decision 1: What does closing the window mid-sequence do?

- **Ask, then abort.** The same question as the Abort button, then the same reset. TortoiseGit's
  `OnCancel` is its Abort button.
- **Save the sequence under `.git` and offer to resume it next time.** Needs a stored format for
  the plan, the owed commit and the rewritten ids, and a resume flow. TortoiseGit has neither.

**Recommended:** ask, then abort.
**Chosen:** ask, then abort.
**Why:** TortoiseGit is the spec, and it writes `tgitrebase.active` only as a lock, never to
resume. Resume would be an addition beyond TortoiseGit's feature set.

### Decision 2: Where is "Are you sure you want to abort the rebase process?" asked?

- **In the notice bar, with Yes / No.** As this dialog already asks "Do you want to stash pop
  now?" and the failed hook's question.
- **In a modal message box, as TortoiseGit does.**

**Recommended:** the notice bar.
**Chosen:** the notice bar.
**Why:** the dialog's other questions are in the notice bar because Slint cannot nest modal
loops, and a running worker must keep reporting while the question shows. The divergence is
recorded.

### Decision 3: How does the replay run off the UI thread?

- **One thread per command that owns the `Sequencer` until it returns.** Snapshots go to the UI
  with `upgrade_in_event_loop`; an `AtomicBool` asks to stop. The Apply Patch dialog works this
  way.
- **The `Sequencer` behind an `Arc<Mutex<..>>`, shared by both threads.** The UI could read it
  at any time, but every read would wait for the git command that holds the lock.
- **One long-lived worker thread fed by a channel.** More plumbing for commands that never
  overlap.

**Recommended:** one thread per command that owns the `Sequencer`.
**Chosen:** one thread per command that owns the `Sequencer`.
**Why:** only one command runs at a time, moving the sequencer makes a borrow across git
impossible, and the UI learns all it needs from the snapshots.

### Decision 4: How does the engine let the caller stop between steps and report progress?

- **A `between` callback on `run`, `continue_with` and `skip_current`, and a
  `Progress::Interrupted` result.** One hook serves both the progress report and the stop.
- **An abort flag stored in the `Sequencer`.** Stops the run, but progress still needs a
  callback, and a flag in a `Clone` struct is shared by its copies.
- **A public `step()` that applies one step, with the loop in the dialog.** Moves the loop's
  rules (Retry, settling) out of the engine.

**Recommended:** a `between` callback and `Progress::Interrupted`.
**Chosen:** a `between` callback and `Progress::Interrupted`.
**Why:** the engine keeps its loop, the core crate stays free of threads, and the check sits
where TortoiseGit has it: between two commits.

### Decision 5: What happens when the abort flag is set and the run then ends with a stop or the end?

- **Abort anyway, in the same job.** The user already said Yes.
- **Show the stop or the finished rebase, and drop the request.** The user would have to abort
  a second time, and a finished rebase could not be undone from the dialog.

**Recommended:** abort anyway.
**Chosen:** abort anyway.
**Why:** it is what TortoiseGit does (the loop exits and Abort is clicked again without a
question), and it is what the user asked for.

### Decision 6: What does the dialog do when the abort itself fails?

- **Stay open, say what state the repository is in, and offer Retry / Close anyway.** The title
  bar's close button then closes.
- **Stay open with the error, as today.** A failure that repeats keeps the window from ever
  closing.

**Recommended:** Retry / Close anyway with the repository's state.
**Chosen:** Retry / Close anyway with the repository's state.
**Why:** it matches TortoiseGit's `RunGitCmdRetryOrAbort`, and the user always learns what is
left behind before the window goes.

### Decision 7: How does typing in the Onto field stop running git on every keystroke?

- **Onto edits run no git at all; the list is computed on a `LatestWorker` keyed by branch,
  upstream, "Preserve merges" and "Force".** The list and the fast-forward check do not depend
  on the Onto text, only the status line does.
- **Debounce the Onto field for 300 ms, then run the whole refresh on a worker.** What the issue
  proposes. It still runs `git log` and two ancestor checks for text that changes neither.

**Recommended:** no git on Onto edits, and the list on a worker.
**Chosen:** no git on Onto edits, and the list on a worker.
**Why:** it removes the work instead of delaying it, and stale results are still dropped for
the choices that do change the list. The test for a stale refresh covers that path.

### Decision 8: How are the changes tested?

- **Free functions (`drive`, `close_step`, `choose_status`, `current_list`) and engine tests on
  temporary repositories.** No window or event loop is needed.
- **A headless test that drives the dialog through Slint.** No rebase test has one today, and
  the faults are in the decisions, not in the drawing.

**Recommended:** free functions with unit tests.
**Chosen:** free functions with unit tests.
**Why:** it follows the pattern #22 set for this dialog and keeps the tests fast and stable.
