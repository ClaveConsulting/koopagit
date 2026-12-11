# Log and Compare Revisions: F7 / Shift+F7 next / previous change — task plan

## Goal

F7 and Shift+F7 step to the next and previous change in the Log and in Compare Revisions, from the
commit list, the file list and a focused pane side, with KoopaGitMerge still stepping one change.

## Spec

`docs/superpowers/specs/2026-12-11-log-and-compare-revisions-diff-pane-f7-s-design.md`

## Drift

None found. The tree matches the spec's account: `pane_key_action` in `diffpane.rs`, the `log-list`
`FocusScope` in `log.slint`, the `keys` `FocusScope` of `FileList` in `common.slint`, and
`keys_a_side_takes_are_not_seen_by_the_window` using F7 as the "pane leaves alone" key.

## Global constraints

- F7 means F7 without Ctrl, ⌘ or Alt. Shift+F7 means F7 plus Shift, without Ctrl, ⌘ or Alt.
- Ctrl+F7, Ctrl+Shift+F7, ⌘+F7 and Alt+F7 are not taken and behave as today.
- Out of scope: F11, Shift+F11, Ctrl+F11, Alt+Up/Down in the Log and Compare Revisions. Ctrl+Up/Down,
  the pane toolbar and `docs/spec/spec-keyboard.md` do not change.
- An empty pane leaves F7 to the window. Dialogs that leave `FileListBridge.change-step` unset
  (Commit, Sync, …) must still reject F7 so it reaches their own keys.
- Only the `docs/divergences.md` row "Keyboard between the file list and the diff pane" changes.
- Product name in prose is "KoopaGit"; tests use the existing helpers in `tests/common`.

## File list

- `crates/koopagit-dialogs/src/diffpane.rs`: `pane_key_action` maps F7 / Shift+F7 to `Change(±1)`; unit test extended.
- `crates/koopagit-ui/ui/log.slint`: the `log-list` `FocusScope` calls `change-step(±1)` for F7 / Shift+F7.
- `crates/koopagit-ui/ui/common.slint`: the `FileList` `keys` `FocusScope` offers F7 / Shift+F7 to `FileListBridge.change-step`.
- `crates/koopagit-dialogs/tests/diffpane.rs`: integration tests for the commit list, file lists, focused sides in Log and Compare Revisions, and KoopaGitMerge's single step.
- `docs/divergences.md`: the one row gets the F7 sentences and the new reason.

## Tasks

### Task 1: F7 in a focused pane side
Deliverable: a focused side takes F7 / Shift+F7 as next / previous change from the caret, in the Log,
Compare Revisions and KoopaGitMerge, and KoopaGitMerge steps exactly one change.
Spec sections: "A focused side of the diff pane", "KoopaGitMerge", the diffpane tests.
Files: `diffpane.rs`, `tests/diffpane.rs`.
Produces: `pane_key_action` returning `Change(1)` / `Change(-1)` for F7 / Shift+F7 without Ctrl or Alt.
Tests: unit test rows for F7, Shift+F7, Ctrl+F7, Ctrl+Shift+F7, Alt+F7; the side tests in a `LogDialog`
and a `FileDiffDialog`; `keys_a_side_takes_are_not_seen_by_the_window` switched to F11 plus a check
that F7 with a side focused does not call `next-difference`.

### Task 2: F7 in the commit list and the file lists, and the docs row
Deliverable: F7 / Shift+F7 in the Log's commit list and in the Log's and Compare Revisions' file
lists send `change-step(±1)`; dialogs without a handler still reject the key. The divergences row
records the keys.
Spec sections: "The Log's commit list", "The changed-files list", "`docs/divergences.md`", the list tests.
Files: `log.slint`, `common.slint`, `tests/diffpane.rs`, `docs/divergences.md`.
Produces: nothing for later tasks.
Tests: Compare Revisions' file list (steps `(1, 1)`, `(1, -1)`, row stays, declined key does not move
the row); a `LogDialog` commit list counting `on_change_step`; the Log's file list reaching
`FileListBridge.change-step`.

## Spec walk

Goal and "The keys" are covered by tasks 1 and 2; each of the four places and the KoopaGitMerge
section map to the tasks above; docs and tests sections map to tasks 2 and 1/2; Out of scope and
Decisions need no task; To-dos is "None".
