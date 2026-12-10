# Commit dialog: the missing checks on OK, merge hint, and small parity gaps: task plan

## Goal

Make the Commit dialog ask the same questions and show the same hints as TortoiseGit's `CCommitDlg`, covering all 15 points of issue #80.

## Spec

`docs/superpowers/specs/2026-12-09-commit-dialog-the-missing-checks-on-ok-m-design.md`. This plan cites its sections and does not restate them.

## Drift

- The spec's account of the tree matches what was read. `try_commit` in `crates/koopagit-dialogs/src/commit.rs` has the order the spec describes as "exists".
- `Context` in `lib.rs` has no `close_on_end()` yet. Four places repeat "invocation, else setting": `export.rs`, `misc.rs`, `refs.rs` (line 944), and one more shape in `refs.rs` that uses `unwrap_or_default()` and stays as it is.
- `commit_message_menu.rs` pastes through the clipboard into the editor. It keeps working with a `TextInput`, so it does not change.
- No spec drift needs a design change.

## Global constraints

- Upstream texts, buttons and IDs are used exactly as the spec's "Upstream texts" table gives them. A quote in Rust is one `"`.
- Every question goes in the notice bar. No "Don't show this message again" boxes.
- The pre-commit hook runs last, after all questions (Decision 3).
- Product name in text is "KoopaGit". Settings keys keep upstream names.
- Pure rules get unit tests in the module that holds them.
- Platform code stays out of shared logic. Record divergences in `docs/divergences.md`.
- Each task ends with `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and the tests for the touched crates passing.

## File list

- `crates/koopagit-core/src/commit.rs`: `cherry_pick_active`, `missing_identity` (pure and on `Repo`), `has_conflict_hints`, `valid_author_date`, `submodule_dirty`.
- `crates/koopagit-core/src/bugtraq.rs`: empty Bug-ID is valid, `bugtraq.warnifnoissue` key, `has_issue`.
- `crates/koopagit-core/src/settings.rs`: `keys::DO_NOT_AUTOSELECT_SUBMODULES`.
- `crates/koopagit-dialogs/src/lib.rs`: `Context::close_on_end()`.
- `crates/koopagit-dialogs/src/export.rs`, `misc.rs`, `refs.rs`: use `Context::close_on_end()`.
- `crates/koopagit-dialogs/src/commit.rs`: identity loop, `/wholeproject`, new checks on OK, merge hint, empty-list text, cancel question and history, close on end, submodule autoselect, editor wiring.
- `crates/koopagit-ui/ui/common.slint`: `FileList.empty-text`.
- `crates/koopagit-ui/ui/commit.slint`: `TextInput` editor in a `ScrollView`, caret text, width marker, font, autofocus of the branch name, new check box, `empty-text`.
- `crates/koopagit-dialogs/tests/commit_layout.rs`: element lookup only if the editor's accessible role changes.
- `docs/divergences.md`: the extended and new rows from the spec.

## Tasks

### Task 1: core rules for the checks
Deliverable: the pure and repository rules the dialog needs, fully unit-tested. Implements spec Part 1, items 1 to 7 and the Tests section for `koopagit-core`.
Files: `koopagit-core` `commit.rs`, `bugtraq.rs`, `settings.rs`.
Produces: `Repo::cherry_pick_active() -> bool`; `commit::missing_identity(env, config) -> bool` and `Repo::missing_identity() -> bool`; `commit::has_conflict_hints(&str, char) -> bool`; `commit::valid_author_date(&str) -> bool`; `Repo::submodule_dirty(&str, bool) -> bool`; `BugTraq::has_issue(&str, &str) -> bool`; `valid_id("")` true; `keys::DO_NOT_AUTOSELECT_SUBMODULES`.

### Task 2: the checks on OK, the identity loop and `/wholeproject`
Deliverable: `try_commit` runs the spec's 13 steps in order with the new questions, `check_user_data` loops through Settings, and `/wholeproject` pre-checks the box. Implements Part 2 "Before the dialog opens" and "On OK".
Files: `koopagit-dialogs` `commit.rs`.
Produces: new `Pending` variants for each question; `State::ignored_submodules`; the notice answers wired in `on_notice_clicked`; the detached-HEAD Yes sets `new-branch` and calls `message-focus`-style focus on the name field (the focus itself is added in task 5).

### Task 3: the dialog's state and hints
Deliverable: the merge hint, amend off during a cherry-pick, the unversioned Yes/No notice, the empty-list text, the cancel question with its hint and message history, and `commit_close_on_end` with `Context::close_on_end()`. Implements Part 2 "State and hints" (points 7, 8, 10, 11, 12, 13) and Part 3 `FileList.empty-text`.
Files: `koopagit-dialogs` `commit.rs`, `lib.rs`, `export.rs`, `misc.rs`, `refs.rs`; `common.slint`; `commit.slint` (the `empty-text` property only).
Produces: `Context::close_on_end() -> CloseOnEnd`; `commit_close_on_end`; `cancel_history`; `Pending::ShowUnversioned`.

### Task 4: do not autoselect submodules
Deliverable: the new check box, its saved value, and `LoadRequest.skip_submodules`. Implements point 9 (Part 2 and Part 3).
Files: `koopagit-dialogs` `commit.rs`; `commit.slint`.
Produces: `in-out property <bool> no-autoselect-submodules` on the dialog.

### Task 5: message editor with caret text, width marker and font
Deliverable: the `TextInput` in a `ScrollView`, the `line/column` text, the width marker, the log font, and the branch name field taking focus. Implements point 14 and Part 3 `commit.slint`.
Files: `commit.slint`; `koopagit-dialogs` `commit.rs`; `tests/commit_layout.rs` if needed.
Produces: `caret_line_col`; properties `message-font-family`, `message-font-size`, `width-marker-text`, `caret-text`; callback `caret-moved(int)`.

### Task 6: divergence notes
Deliverable: the extended "Questions inside dialogs" row and three new rows. Implements the Divergences section.
Files: `docs/divergences.md`.

## Spec walk

Goal, Upstream texts: tasks 2 and 3. Part 1: task 1. Part 2 before open and on OK: task 2. State and hints: tasks 3 and 4. Message editor: task 5. Part 3: tasks 3, 4 and 5. Divergences: task 6. Tests: with each task. To-dos: none.
