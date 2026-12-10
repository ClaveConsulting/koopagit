# Task plan: Rebase, RefLog and commit-message menus (#92)

**Goal:** the Rebase list, the RefLog list and the two message boxes get TortoiseGit's menu
entries and questions, as the spec lists them.

**Spec:** `docs/superpowers/specs/2026-12-10-rebase-reflog-and-commit-message-menus-t-design.md`

## Drift

- The issue cites line numbers from commit 62a9153. The tree has moved (#22, #32), but every
  part the spec describes is still there: `menus::rebase::build` with its own actions,
  `LogMask::rebase(false)` without `Log`, the fixed `-m 1` in `Sequencer::apply`,
  `Stop::Failed` shown with a status line, the post buttons only when no stash is held, and the
  Commit-only message menu. No drift changes the design.
- `rebase.slint` gates the P / S / Q / E / Space keys and the double-click on `editable`, which
  also gates Up / Down and the split button. The spec wants the keys at `Stopped` but Up / Down
  `Choose`-only, so the dialog gets a second property for the action keys.
- `prompt::text` closes on `None` and stays open with a notice on `Some(text)`. The Find box
  keeps the box open by returning an empty notice on a match.

## Global constraints

- Labels are TortoiseGit's, with the `&` accelerators the spec gives ("Search &log
  messages...", "Paste &last commit message", "Paste r&ecent message", "Cu&t", "Cop&y",
  "&Paste").
- Notice texts verbatim: "Cherry-pick failed (please see log in the cherry pick/rebase dialog
  for details)! Skip this commit?"; "The current commit will be empty (e.g., due to conflict
  resolution). Skip the commit or keep the message only commit?"; "Do the same for the rest";
  "Choose a parent with Continue, or Skip or Abort."; "No matching entry found."; the merge
  question lines `"<full hash>" - "<subject>"`, `is a merge commit.`, `Which parent do you want
  to pick?`.
- Parent button titles: subject cut to 20 characters plus `...`, then ` (<short hash>)`; only
  Parents 1 and 2.
- Merge history: `History\merge`, value `logmsgs`, at most `MaxHistoryItems` (default 25).
- Builders stay pure and tested; product name "KoopaGit"; settings keys keep upstream names.
- Every task ends with `cargo fmt --all --check`, clippy with `-D warnings`, and the tests.

## Files

- `crates/koopagit-core/src/log.rs`: `Repo::log_entries`.
- `crates/koopagit-core/src/rebase.rs`: `Stop::ChooseParent`, `set_mainline`, parent-question
  continue / skip.
- `crates/koopagit-core/src/bugtraq.rs`: `BugTraq::find_bug_ids`.
- `crates/koopagit-dialogs/src/menus/log.rs`: rebase mask keeps `Log`, `rebase_row_started`.
- `crates/koopagit-dialogs/src/menus/rebase.rs`: only `cycle_action` stays.
- `crates/koopagit-dialogs/src/rebase.rs`: shared menu and `LogActions`, pending rows at a stop,
  the replay questions, Restart Rebase.
- `crates/koopagit-dialogs/src/logactions.rs`: free `copy_commit`, bisect / pull / stash helpers.
- `crates/koopagit-dialogs/src/findbox.rs` (new): the Find box and its pure `find_next`.
- `crates/koopagit-dialogs/src/menus/reflog.rs`, `reflog.rs`: the new RefLog entries.
- `crates/koopagit-dialogs/src/menus/commitmsg.rs`, `commit_message_menu.rs`, `commit.rs`,
  `refs.rs`: greyed clipboard entries, shared wiring, the Merge message menu and history.
- `crates/koopagit-dialogs/src/viewers.rs`: Blame "Copy log to clipboard".
- `crates/koopagit-ui/ui/msgbox.slint`, `rebase.slint`, `common.slint`, `commit.slint`,
  `refs.slint`: notice check box, action-key property, `MessageEdit`, message menus.
- `docs/divergences.md`: the rows the spec names.

## Tasks

### Task 1: the Rebase list menu

The Rebase list shows the §2 log-list menu with the rebase mask, runs it through `LogActions`,
lets pending rows change at a stop, and offers the Find box; Blame copies in the §2.4 format.
Spec: Part 1, Part 5, Part 6 (Rebase half), Divergences ("Context menus", Rebase pending rows).
Files: core `log.rs`, `menus/log.rs`, `menus/rebase.rs`, `rebase.rs`, `logactions.rs`,
`findbox.rs`, `viewers.rs`, `rebase.slint`, `docs/divergences.md`.
Produces: `Repo::log_entries(&self, ids: &[String]) -> Result<Vec<LogEntry>>`;
`LogMenuInput::rebase_row_started: bool`; free
`logactions::copy_commit(workdir, entry, with_paths, relative_dates) -> CopyCommit`;
`findbox::find_next(rows: &[String], focused: Option<usize>, needle: &str) -> Option<usize>`
and `findbox::open(on_find)`; `rebase::plan_index(display_row, n) -> usize`.

### Task 2: questions during the replay

A merge cherry-pick asks for its parent; a failed pick asks Skip / Retry / Cancel with "Do the
same for the rest"; an empty pick asks Commit / Skip / Cancel.
Spec: Part 2 (check box, parent question, failed pick), Divergences (Rebase questions).
Files: core `rebase.rs`, `rebase.rs` (dialog), `msgbox.slint`, `rebase.slint`, `divergences.md`.
Produces: `Stop::ChooseParent { index, parents }`; `Sequencer::set_mainline(index, parent)`;
`FailedReply` and `failed_reply(output, action, auto_skip)`; `State::auto_skip_failed`.

### Task 3: Restart Rebase

A finished rebase offers "Restart Rebase" (rebase mode), also after the stash question, and
restarting opens a fresh dialog without `/upstream:`.
Spec: Part 2 "Restart Rebase", Decision 6, Divergences (finished buttons).
Files: `rebase.rs` (dialog), `divergences.md`.
Produces: `finished_buttons(cherry_pick) -> &[&str]`; `State::restart`; `run` loops.

### Task 4: the RefLog menu

The RefLog / Stash List menu gains Stash Pop / Stash List, the Bisect entries, Pull on the HEAD
row and "Search log messages...", run through shared `pub fn`s.
Spec: Part 3, Part 6 (RefLog half), Divergences (RefLog rows, Ctrl+F row).
Files: `menus/reflog.rs`, `reflog.rs`, `logactions.rs`, `divergences.md`.
Produces: `ReflogMenuInput::{bisect_active, stash_exists, is_stash_top}`; `logactions::bisect_job`
style helpers taking the work tree and hashes.

### Task 5: the message boxes

Both message boxes use `MessageEdit`; Cut / Copy / Paste grey when they cannot act; the Merge
box gets the history entries and saves its history; a recent message fills the Bug-ID field.
Spec: Part 4, Divergences ("Commit message editor").
Files: `bugtraq.rs`, `menus/commitmsg.rs`, `commit_message_menu.rs`, `commit.rs`, `refs.rs`,
`common.slint`, `commit.slint`, `refs.slint`, `divergences.md`.
Produces: `BugTraq::find_bug_ids(&self, message) -> String`;
`MessageMenuInput::{has_selection, can_paste, commit_entries}`; generic `wire` over an editor
trait; `recent_message_reply(text, template, m) -> Replace | Insert | Nothing`.

## Spec coverage

Goal 1 and Part 1: Task 1. Goal 2 (pending rows): Task 1. Goal 3: Task 3. Goal 4: Task 2.
Goal 5 and Part 3: Task 4. Goal 6 and Part 4: Task 5. Goal 7 and Part 5: Task 1. Part 6: Tasks 1
and 4. Divergences: each task edits its rows. Tests: each task carries the tests the spec names
for its part. To-dos: none.
