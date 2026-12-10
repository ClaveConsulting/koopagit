# Plan: Log menu fixes (#91)

## Goal

Make "Compare change sets", "Unified diff with" a merge, "Revert changes by these commits", Sync's "Search log messages" and the message-pane menu behave as TortoiseGit does.

## Spec

`docs/superpowers/specs/2026-12-10-log-menu-compare-change-sets-and-show-ex-design.md` (Parts 1 to 5, Documentation, Tests).

## Drift

None found. The tree matches the spec's description: `LogActions::run` shares one arm for the two compare actions, `show_combined_diff` runs one command for two sub-entries, `LogMask::sync()` returns the default mask, and `sync.rs` passes an empty `find`.

## Global constraints

- Product name in boxes: title "KoopaGit".
- Boxes use `confirm` or `confirm_default` with the exact texts and buttons of the spec.
- Git runs through `koopagit_core::git_cli::Git`. Pure argument builders are `pub fn`s with unit tests.
- Long work runs on `crate::worker::background`. Dialogs are opened on the UI thread.
- Every divergence is recorded in `docs/divergences.md`.
- Verification: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`.

## File list

- `crates/koopagit-dialogs/src/logactions.rs`: compare change sets, merge diff, revert flow, their pure helpers and tests.
- `crates/koopagit-dialogs/src/menus/log.rs`: `LogMask::sync()` without the Find entry, and its tests.
- `crates/koopagit-dialogs/src/sync.rs`: comment on the unused `find` hook.
- `crates/koopagit-dialogs/src/log.rs`: pure `message_menu`, `message-menu-enabled` updates, tests.
- `crates/koopagit-ui/ui/log.slint`: `message-menu-enabled` property and the message pane's `enabled`.
- `docs/spec/spec-menus.md`, `docs/divergences.md`: documentation rows.

## Tasks

### Task 1: Compare change sets and merge diffs

Deliverable: "Comp&are change sets" builds two `format-patch` patches and diffs them. "Unified diff with" a merge runs upstream's three commands, reads `diff.context`, and reports failures and "No extra changes after merge". Spec Parts 1 and 2. Files: `logactions.rs`. Produces `change_set_patch_args(id) -> Vec<String>`, `merge_diff_args(id, k, context: Option<u32>) -> Vec<String>` and `has_extra_changes(id, output) -> bool`.

### Task 2: Revert changes by these commits

Deliverable: revert runs one commit at a time in the background, collects `MERGE_MSG`, asks Skip or Abort, and ends with the "OK / Commit" box. Spec Part 3. Files: `logactions.rs`. Produces `revert_args(id, parent) -> Vec<String>`, `revert_parent(selected_commits, k) -> u32` and `append_revert_message(&mut String, &str)`. Includes the real-repository test.

### Task 3: Sync and message-pane menus, and documentation

Deliverable: Sync's lists no longer show "Search log messages...", the message-pane menu opens only for one selected row, and the docs record all divergences. Spec Parts 4 and 5, Documentation. Files: `menus/log.rs`, `sync.rs`, `log.rs`, `log.slint`, both docs. Produces `LogMask::sync()` without `FindEntry` and `message_menu(selected, real_commit, has_text_selection) -> Option<Menu>`.
