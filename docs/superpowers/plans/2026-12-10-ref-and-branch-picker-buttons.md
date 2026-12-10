# Plan: ref and branch picker buttons (#86)

## Goal

Give Push, Pull/Fetch, Sync, Rebase, Request Pull and Commit Is On Refs the browse buttons
TortoiseGit has next to their ref fields, backed by the existing picker processes.

## Spec

`docs/superpowers/specs/2026-12-10-ref-and-branch-picker-buttons-in-push-pu-design.md`. This plan
cites its sections and does not restate them.

## Drift

- The spec says a picked ref reaches the dialog through the picker callback. `launcher_picker`
  needs a `Send` closure, so it cannot hold `Rc` state. Sync, Rebase and Push therefore read their
  state from the dialog (`weak.upgrade()`). Rebase adds a small `upstream-picked(string)` callback
  so the Rust state (`State::upstreams`) is changed on the UI thread by the dialog's own handler.
- Sync's local branch pick re-reads `repo.local_branches()` before `select_or_add`. The `options`
  function indexes into a fresh `local_branches()` list, so the model must keep the same order.
- Request Pull has no initial focus (`forward-focus` goes to the key scope). The keyboard test
  presses Tab twice: once to Start and once to `...`.

## Global constraints

- Menu button: 28 px wide, text `▸`, no mnemonic, entries "Reference Browser", "Log", "RefLog".
- `...` button: 32 px wide, no mnemonic, tab stop; Space or Enter press it.
- Menu button opens on click, Space, Enter and F4. Escape closes it and calls nothing.
- Pickers run as `/command:refbrowse|log|reflog` with `/outfile:`, with the work tree as path.
- Pick kinds: Push Local 3, Push Remote 4, Pull/Fetch 4, Sync Local 1, Sync Remote 4, Rebase all.
- A pick that arrives after the button's enable condition stopped holding is ignored.
- Product copy and divergences are recorded in `docs/divergences.md`.

## File list

- `crates/koopagit-ui/ui/remote_widgets.slint`: new `PickMenuButton`.
- `crates/koopagit-ui/ui/{push,pullfetch,sync,rebase,subadd,extras}.slint`: the buttons and callbacks.
- `crates/koopagit-dialogs/src/pick.rs`: `combo_text`, `split_remote_ref`, `select_or_add` and tests.
- `crates/koopagit-dialogs/src/{push,pullfetch,sync,rebase,subadd,extras}.rs`: the handlers.
- `crates/koopagit-dialogs/tests/{keyboard_remote,keyboard_misc}.rs`: keyboard tests.
- `docs/divergences.md`: Commit Is On Refs row, two new "Remote operations" entries.

## Tasks

### Task 1: the picker buttons in all six dialogs

Deliverable: the pure helpers, `PickMenuButton`, and the buttons with their handlers in Push,
Pull/Fetch, Sync, Rebase, Request Pull and Commit Is On Refs. Spec sections: Design (shared menu
button, pure helpers, and each dialog's section), `docs/divergences.md`. The helpers are
`combo_text(&str) -> String`, `split_remote_ref(&str) -> Option<(String, String)>` and
`select_or_add(&mut Vec<String>, &str) -> usize`.

### Task 2: keyboard tests for every new button

Deliverable: a keyboard test per dialog, as the spec's Tests section lists. Files:
`keyboard_remote.rs` (Push, Pull/Fetch, Sync, Rebase) and `keyboard_misc.rs` (Request Pull,
Commit Is On Refs). Each test reaches the button by Tab from the field, and checks that a disabled
button is skipped and does not call back.
