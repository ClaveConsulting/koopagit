# Log and Compare Revisions diff pane: F7 / Shift+F7 jump to the next / previous change

Issue: #157

## Goal

In the Log and in Compare Revisions (`FileDiffDialog`), F7 jumps to the next change of the file
shown in the diff pane, and Shift+F7 to the previous one. These are the keys KoopaGitMerge
already uses (TortoiseGitMerge `ID_NAVIGATE_NEXTDIFFERENCE` / `ID_NAVIGATE_PREVIOUSDIFFERENCE`).

They work in the same three places where Ctrl+Down / Ctrl+Up work today:

1. the Log's commit list,
2. the changed-files list (the Log's and Compare Revisions'),
3. a focused side of the diff pane. With a side focused, the caret moves to the change after (or
   before) the caret, as in KoopaGitMerge.

In KoopaGitMerge, one F7 still steps exactly one change. `docs/divergences.md` records the keys,
and tests cover them.

Out of scope: F11, Shift+F11, Ctrl+F11 and Alt+Up/Down in the Log and Compare Revisions. Ctrl+Up
and Ctrl+Down stay as they are.

## What is there today

Line numbers are from commit 92b053b.

- **KoopaGitMerge's window keys.** `ViewerKeys.next-difference` and `previous-difference`
  (`crates/koopagit-ui/ui/diffpane.slint:63-68`) match F7, F11, Ctrl+Down, Alt+Down and
  Shift+F7, Shift+F11, Ctrl+F11, Ctrl+Up, Alt+Up. The `DiffViewer` window's `FocusScope`
  (`crates/koopagit-ui/ui/viewers.slint:55-58`) calls `next-difference()` /
  `previous-difference()` for them. `run_merge_diff` (`crates/koopagit-dialogs/src/viewers.rs:966-977`)
  answers with `pane.key_next_change()` / `key_previous_change()`
  (`crates/koopagit-dialogs/src/diffpane.rs:1510-1535`). With a side focused, these start from
  the side's caret and move it; otherwise they step from the current change.
- **A focused side of the pane.** Each side is a `FocusScope` (`diffpane.slint:703-723`) whose
  `side-key` calls `DiffPane.side-key` in Rust, `DiffPaneModel::pane_key`
  (`diffpane.rs:1335-1370`). `pane_key_action` (`diffpane.rs:678-727`) maps Ctrl+Up / Ctrl+Down
  (without Shift) to `PaneKey::Change(-1)` / `Change(1)`, which runs `change_from_caret`. When
  the side takes a key, the `FocusScope` returns `accept`, so the key does not reach the window's
  `FocusScope` behind it. F7 is not mapped today: the side rejects it and the window takes it.
  An empty pane (a placeholder) rejects `Change` keys too.
- **The Log's commit list.** The `log-list` `FocusScope` (`crates/koopagit-ui/ui/log.slint:483-488`)
  turns Ctrl+Up / Ctrl+Down (Ctrl or ⌘) into `root.change-step(-1 / 1)`. `log.rs:2534-2547`
  answers with `pane.previous_change()` / `next_change()`.
- **The changed-files list.** The shared `FileList` component's `keys` `FocusScope`
  (`crates/koopagit-ui/ui/common.slint:362-371`) offers Ctrl+Up / Ctrl+Down to
  `FileListBridge.change-step(list-id, ±1)`. When the dialog returns `true`, the list accepts the
  key. Otherwise the list moves its own focus as before. Only the Log (`log.rs:2544`) and Compare
  Revisions (`crates/koopagit-dialogs/src/filediff.rs:404-414`) answer `change-step`, and both
  return `true`. The Commit, Sync and other dialogs that use `FileList` leave the callback
  unset, so it returns `false`.
- **No other F7.** Nothing in `log.slint`, `filediff.slint` or `common.slint` uses F7 today.

## The keys

In each of the three places below, "F7" means the F7 key without Ctrl, ⌘ or Alt. "Shift+F7" is
the same key with Shift and without Ctrl, ⌘ or Alt. Ctrl+F7, ⌘+F7 and Alt+F7 are not taken,
and behave as today.

### A focused side of the diff pane (`diffpane.rs`)

`pane_key_action` maps F7 to `PaneKey::Change(1)` and Shift+F7 to `PaneKey::Change(-1)`, when
Ctrl is not held. The existing `alt` check at the top already leaves Alt+F7 alone. The check for
F7 sits before the `if ctrl` block, so its result does not depend on that block.

This one change covers every window that holds the pane: the Log, Compare Revisions and
KoopaGitMerge's two-way view. The caret moves to the change after (or before) the caret, with
`change_from_caret`, as Ctrl+Down / Ctrl+Up do today. The key-release step that scrolls the
caret into view again (`key_released`) applies to F7 as to any key a side takes.

An empty pane leaves F7 to the window, as it does Ctrl+Down today.

### The Log's commit list (`log.slint`)

The `log-list` `FocusScope` calls `root.change-step(1)` for F7 and `root.change-step(-1)` for
Shift+F7, and accepts the key. The check sits next to the Ctrl+Up / Ctrl+Down check. No Rust
change is needed: `log.rs` already answers `change-step`.

### The changed-files list (`common.slint`)

The `FileList` `keys` `FocusScope` offers F7 as `FileListBridge.change-step(root.list-id, 1)` and
Shift+F7 as `FileListBridge.change-step(root.list-id, -1)`. It accepts the key when the dialog
returns `true`, and rejects it otherwise. In the Log and Compare Revisions the dialog returns
`true`, so the pane steps one change. In the Commit dialog, Sync and every other dialog that
leaves `change-step` unset, the key is rejected and reaches the dialog's own keys, as F7 does
today. No Rust change is needed.

### KoopaGitMerge

With a side focused, the side now takes F7 and Shift+F7 and accepts them. The window's
`FocusScope` therefore never sees them, so `next-difference()` is not called and the caret moves
one change, not two. The result is the same as before: both paths run `change_from_caret` from
the focused side's caret.

With no side focused, or with an empty pane, the side does not take F7, and the window handles it
as today. F11, Shift+F11, Ctrl+F11 and Alt+Up/Down are still handled by the window only.

## `docs/divergences.md`

The row "Keyboard between the file list and the diff pane" (line 118) gets these sentences after
"Ctrl+Shift+Up/Down switch to the previous or next file …":

> F7 and Shift+F7 jump to the next and previous change of the shown file from the Log's commit
> list, from the file list and from a focused pane side, the same keys as KoopaGitMerge; with a
> side focused, its caret moves to the change. On macOS, F7 needs fn, or the setting "Use F1, F2,
> etc. keys as standard function keys".

Its "Reason" column gets: "F7 / Shift+F7 match KoopaGitMerge (TortoiseGitMerge's next/previous
difference)." The TortoiseGit column stays: TortoiseGit's Compare Revisions and Log have no diff
pane. The rows "Compare Revisions (Changed Files)" (line 115) and "Ctrl+Up/Down in the Log"
(line 135) stay as they are.

## Tests

In `crates/koopagit-dialogs/src/diffpane.rs`, the unit test `pane_keys_map_to_caret_actions`
gets:

- F7 maps to `Change(1)`, Shift+F7 to `Change(-1)`.
- Ctrl+F7, Ctrl+Shift+F7 and Alt+F7 map to `None`.

In `crates/koopagit-dialogs/tests/diffpane.rs`:

- **The file list.** `ctrl_arrows_in_a_file_list_are_offered_to_the_dialog` (or a new test beside
  it) presses F7 and Shift+F7 in Compare Revisions' file list: `change-step` gets `(1, 1)` and
  `(1, -1)`, and the current row stays. When the dialog returns `false`, F7 does not move the
  row.
- **The Log's commit list.** A new test shows a `LogDialog` with rows and focus in the commit
  list, counts `on_change_step`, and checks that F7 sends `1` and Shift+F7 sends `-1`.
- **The Log's file list.** The same test, or `log_pane_keys_stay_in_the_pane_and_ctrl_d_returns_to_the_list`,
  checks that F7 and Shift+F7 in the Log's file list reach `FileListBridge.change-step`.
- **A focused side, in the Log and in Compare Revisions.** With `five_blocks()` shown and a side
  focused, the caret placed between two changes, F7 moves the caret and `current` to the change
  after the caret, and Shift+F7 to the change before it. This sits beside
  `ctrl_up_down_in_a_side_start_from_the_caret`, once for a `LogDialog` and once for a
  `FileDiffDialog`.
- **KoopaGitMerge steps one change.** `keys_a_side_takes_are_not_seen_by_the_window` today uses
  F7 as the key "the pane leaves alone". It changes to F11, which the window still takes. It also
  checks that F7 with a side focused does not call the window's `next-difference`.
  `merge_difference_keys_start_from_the_caret` in `tests/keyboard_viewers.rs` stays as it is and
  must still pass: it checks that F7 and Shift+F7 move exactly one change from the caret.

## Out of scope

- F11, Shift+F11, Ctrl+F11 and Alt+Up/Down in the Log and Compare Revisions. F11 is Show Desktop
  on macOS.
- Any change to Ctrl+Up / Ctrl+Down, to the pane toolbar's ↑ / ↓ buttons, or to
  `docs/spec/spec-keyboard.md`.

## To-dos

None.

## Decisions

### Decision 1: Where does a focused pane side take F7?

- **In `pane_key_action` in Rust.** One line of mapping beside Ctrl+Up/Down, covered by the
  existing unit test, and the same for every window that holds the pane.
- **In the side's Slint handler, with `ViewerKeys.next-difference`.** Would also take F11 and
  Alt+Up/Down, which the item keeps out, and needs a new callback into Rust.

**Recommended:** in `pane_key_action`.
**Chosen:** in `pane_key_action`.
**Why:** the pane already routes Ctrl+Up/Down through it to `change_from_caret`, so F7 gets the
same caret behaviour with no new path.

### Decision 2: How does KoopaGitMerge avoid a double step?

- **The side accepts F7, so the window never sees it.** Slint gives the key to the focused side
  first and passes it to the window's `FocusScope` only when the side rejects it.
- **The window's handler skips F7 when a side is focused.** Needs a new check in
  `viewers.slint` and keeps two paths for the same key.

**Recommended:** the side accepts F7.
**Chosen:** the side accepts F7.
**Why:** this is how Ctrl+Down already works in KoopaGitMerge, and both paths end in
`change_from_caret` from the same caret, so the result does not change.

### Decision 3: Which modifiers count as F7 and Shift+F7?

- **F7 and Shift+F7 only, without Ctrl, ⌘ or Alt.** Other chords with F7 behave as today.
- **Any F7, with Shift deciding the direction.** Would also take Ctrl+F7, which KoopaGitMerge
  does not bind to a difference step.

**Recommended:** F7 and Shift+F7 only.
**Chosen:** F7 and Shift+F7 only.
**Why:** the item asks for these two keys, and `ViewerKeys` matches exact chords in KoopaGitMerge.

### Decision 4: What does F7 do in the file list of a dialog with no diff pane?

- **Offer it to `FileListBridge.change-step` and reject it when the dialog declines.** The
  Commit, Sync and other dialogs leave the callback unset, so F7 behaves there as today.
- **Take F7 only in the Log's and Compare Revisions' file lists, with a new property.** Adds a
  flag to `FileList` for what the callback already decides.

**Recommended:** offer it to `change-step`.
**Chosen:** offer it to `change-step`.
**Why:** Ctrl+Up/Down already work this way in the same `FocusScope`.

### Decision 5: Which rows of `docs/divergences.md` change?

- **Only "Keyboard between the file list and the diff pane".** The issue names it, and it already
  covers the Log and Compare Revisions together.
- **Also "Compare Revisions (Changed Files)" and "Ctrl+Up/Down in the Log".** Repeats the same
  fact in three rows.

**Recommended:** only "Keyboard between the file list and the diff pane".
**Chosen:** only "Keyboard between the file list and the diff pane".
**Why:** one row per fact keeps the file easy to keep right.
