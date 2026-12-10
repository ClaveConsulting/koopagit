# Task plan: Sync and rebase-after-fetch

**Goal:** Pull, Fetch, Sync, Push and Clone follow TortoiseGit's after-fetch questions, remembered
answers, `pull.rebase`, push hooks and post buttons, with the decisions as pure, tested functions.

**Spec:** `docs/superpowers/specs/2026-12-10-sync-and-rebase-after-fetch-push-hooks-u-design.md`

## Drift

- `ConfigMap` keeps its values private and has no way to list them. `submodule_name_for_path`
  needs the `submodule.<name>.path` entries, so `ConfigMap` gets an `entries()` iterator and the
  function takes a `&ConfigMap` (the parsed `git config --list -z`).
- The Pull/Fetch dialog only rebases after a fetch from a named remote (`rebase && !use_url`).
  The spec does not change that, so the URL case of `after_fetch_upstream` (`FETCH_HEAD`) is
  reached only by an all-remotes fetch fallback and the unit tests.
- The message box's check box shows its text without access keys, so the check text is
  "Don't show this message again" without the `&`.
- `PostAction` is a struct of fields, not an enum. The third kind is a new field
  `local: Option<LocalAction>`; a button with it set runs the action.

## Global constraints

- Settings keys keep upstream names: `OpenRebaseRemoteBranchEqualsHEAD`,
  `OpenRebaseRemoteBranchUnchanged`, `OpenRebaseRemoteBranchFastForwards`,
  `MergeConflictsNeedsCommit`, `PushAllBranches`, `ShowBranchRevisionNumber` (default off), all
  root-level.
- Stored values: Yes 6, No 7; custom buttons 1, 2, 3; a value only stored when the box is ticked.
- Question texts verbatim from the spec's "How TortoiseGit does it" section.
- Product name "KoopaGit" in message-box titles.
- `/command:rebase` switches: `/autostart`, `/preservemerges`, `/afterfetch`.
- Every change ends with `cargo fmt --check`, clippy `-D warnings` and `cargo test` passing.

## File list

- `crates/koopagit-core/src/afterfetch.rs` (new): pure decisions: `pull_rebase`,
  `after_fetch_upstream`, questions, step function, stored values, push-all, submodule name.
- `crates/koopagit-core/src/lib.rs`: registers the module.
- `crates/koopagit-core/src/gitconfig.rs`: `ConfigMap::entries`.
- `crates/koopagit-core/src/commands.rs`: `PushOptions::show_revision_number` and the `rev-list`
  step.
- `crates/koopagit-dialogs/src/msgbox.rs`: `ask_async_with_check`, `ask_remembered`.
- `crates/koopagit-dialogs/src/afterfetch.rs` (new): the shared after-fetch flow.
- `crates/koopagit-dialogs/src/rebase.rs`: the three switches and the after-fetch post buttons.
- `crates/koopagit-proc/src/cli.rs`: the three switches in the rebase subcommand.
- `crates/koopagit-dialogs/src/progress.rs`: `run_then`, `LocalAction`, `When::FailureWithout`.
- `crates/koopagit-dialogs/src/reset.rs`: a preselected reset type.
- `crates/koopagit-dialogs/src/clone.rs`: "Explore to".
- `crates/koopagit-dialogs/src/pullfetch.rs`: `pull_rebase`, the flow, post lists, conflict hint,
  "see changes", submodule default.
- `crates/koopagit-dialogs/src/sync.rs`: push hooks, Fetch & Rebase flow, `pull.rebase`.
- `crates/koopagit-dialogs/src/hookrun.rs`: `post_push_result`.
- `crates/koopagit-dialogs/src/push.rs`: remembered push-all box, `ShowBranchRevisionNumber`.
- `docs/divergences.md`, `docs/spec/spec-settings-remote.md`: the documentation changes.

## Tasks

### Task 1: the pure after-fetch decisions

Deliverable: `koopagit_core::afterfetch` with every decision of the spec's "Pure decisions"
section, and the push builder's revision-number step, all unit-tested.
Spec: Design > Pure decisions; Tests > `koopagit-core`.
Files: `afterfetch.rs`, `lib.rs`, `gitconfig.rs`, `commands.rs`.
Produces: `PullRebase::{Off, On, Merges}` and `pull_rebase(Option<&str>, Option<&str>, bool)`;
`after_fetch_upstream(&str, bool, &str, Option<(&str, &str)>) -> Option<String>`;
`Checks::{PullFetch, Sync, None}`; `Facts { upstream, head, old_hash, new_hash,
upstream_in_head, head_in_upstream }`; `Question::{UpToDate, Unchanged, FastForward}` with
`key()`, `text()`, `buttons()`, `default_button()`, `values()` and `answer(Option<usize>)`;
`Answer::{Yes, No, Merge, Rebase, Abort}`; `Step::{Ask(Question), Merge, Rebase, Stop,
ShowIncoming}`; `next_step(Checks, &Facts, &[(Question, Option<Answer>)]) -> Step`;
`stored_answer(Question, u32) -> Option<Answer>`, `stored_value(Question, Answer) -> u32`;
`push_all_branches_stored(u32) -> bool`, `push_all_branches_store(bool, Option<Answer>) ->
Option<u32>`; `submodule_name_for_path(&ConfigMap, &str) -> Option<&str>`;
`PushOptions::show_revision_number`.

### Task 2: remembered message boxes, the shared flow and the Rebase switches

Deliverable: the non-blocking remembered message box, `afterfetch::run`, and `/command:rebase`
with `/autostart`, `/preservemerges` and `/afterfetch` (post buttons "Show log", "Push...",
"Send Mail...", "Rebase...").
Spec: Design > A remembered-answer message box; The shared after-fetch flow; Rebase dialog.
Files: `msgbox.rs`, dialogs `afterfetch.rs`, `rebase.rs`, `cli.rs`, dialogs `lib.rs`.
Produces: `msgbox::ask_async_with_check(title, text, buttons, default, check, on_answer(Option
<usize>, bool))`; `msgbox::ask_remembered(Remembered { key, text, buttons, values, default },
on_answer(Option<usize>))`; `afterfetch::AfterFetch { workdir, upstream, old_hash, checks,
autostart, preserve_merges }`, `afterfetch::run(AfterFetch, on_end(Step))`,
`afterfetch::rebase_invocation(...) -> Invocation` and `afterfetch::read_facts(...)`.

### Task 3: post buttons that run in the process, and Clone's "Explore to"

Deliverable: `PostAction` can run a `LocalAction` (Reset, Explore to); the progress window has
`run_then`, which calls back with the result and output before the post buttons show and
reports whether a post button closed the window; Clone offers "Explore to".
Spec: Design > Pull and Fetch (the progress-window and post-button bullets); Clone.
Files: `progress.rs`, `reset.rs`, `clone.rs`, the other `PostAction` literals.
Produces: `LocalAction::{Reset { rev, reset_type }, ExploreTo(PathBuf)}`,
`PostAction::local(label, when, action)`, `When::FailureWithout(&'static str)`,
`progress::run_then(job, on_done(bool, String)) -> Result<Ended, PlatformError>` with
`Ended { ok, output, post_clicked }`, `reset::show_with_type(workdir, rev, ResetType, on_done)`.

### Task 4: Pull and Fetch

Deliverable: the Pull/Fetch dialog uses `pull_rebase`, `after_fetch_upstream` and the shared
flow inside its progress window, keeps its post buttons, offers Reset, handles conflicts with
the hint and "Do you want to see changes?", and fills Remote Branch from the parent's
`submodule.<name>.branch`. `rebase_after_fetch` is removed.
Spec: Goal items 4 to 9; Design > Pull and Fetch; Documentation (divergence lines on Pull
Reset, Launch Rebase After Fetch and non-blocking boxes); Tests > dialogs.
Files: `pullfetch.rs`, `docs/divergences.md`.

### Task 5: Sync

Deliverable: Sync's Push and Push tags run the pre-push and post-push hooks on a worker; Fetch &
Rebase reads the old hash and runs the flow with `Checks::Sync`; Pull with `pull.rebase` runs it
with `Checks::None` and autostart.
Spec: Goal items 1, 2, 5; Design > Sync; Documentation (§2.4).
Files: `sync.rs`, `hookrun.rs`, `docs/spec/spec-settings-remote.md`.

### Task 6: Push

Deliverable: the push-all question is a non-blocking message box remembered under
`PushAllBranches`; `ShowBranchRevisionNumber` adds the `rev-list` step.
Spec: Goal item 11; Design > Push; Documentation (§2.1 and the `rev-list` divergence line).
Files: `push.rs`, `docs/divergences.md`, `docs/spec/spec-settings-remote.md`.

## Spec coverage

Pure decisions: task 1. Message box: task 2. Shared flow: task 2. Pull and Fetch: tasks 3 and 4.
Sync: task 5. Rebase dialog: task 2. Push: tasks 1 and 6. Clone: task 3. Documentation:
tasks 4, 5 and 6. Tests: each task's own.
