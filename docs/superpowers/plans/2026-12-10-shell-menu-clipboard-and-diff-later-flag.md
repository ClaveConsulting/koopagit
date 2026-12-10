# Shell menu: clipboard and "Diff later" flags, SimpleContext, accelerators, per-item NoContextPaths, Shift in Nautilus

**Goal:** the file-manager context menu follows the parts of `docs/spec/spec-shell.md` it skips
today: keys read at the click, the clipboard and "Diff later" flags, `SimpleContext`,
`ShellMenuAccelerators`, per-item `NoContextPaths`, Shift in Nautilus, overlay list variables, and
no "Enable drag context menu" check box.

**Spec:** `docs/superpowers/specs/2026-12-10-shell-menu-clipboard-and-diff-later-flag-design.md`

## Drift

- The spec says the drag check box is at `pages.rs:332`. It is now at `pages.rs:371`, inside the
  "look" page's option list. No test counts that page's options, so the spec's "update the
  settings test" becomes a new test that the page has no `EnableDragContextMenu` option.
- The Windows crate cannot run its tests on Linux, but `cargo check --target
  x86_64-pc-windows-msvc -p koopagit-explorer --tests` works on this machine. Every task that
  touches `com.rs` is checked that way.
- `PATCHINCLIPBOARD` is set only "with items", but `analyse` today puts the background folder in
  `sel.folder` too. The rule is applied on `items` after the `NoContextPaths` filter (Part 7).

- The spec's `SimpleContext` test says an untracked folder without the setting has neither
  `INGIT` nor `FOLDERINGIT`. In the tree the admin-dir mask already gives every folder in a work
  tree `FOLDERINGIT` (the empty-folder test asserts it). The test checks `INGIT` and `NORMAL`.

## Global constraints

- TortoiseGit is the spec. Every divergence goes in `docs/divergences.md`, Shell integration table.
- The menu never adds `/alternative` when it is built. Only the click decides it.
- Ctrl wins over Shift in `action_for`.
- JSON: `"shiftInvoke"` / `"ctrlInvoke"` appear only when the item has that action.
- The "Diff with" label compacts the stored path to 39 characters.
- `SimpleContext` (DWORD, default 0), `ShellMenuAccelerators` (DWORD, default 1). Keys
  `keys::SIMPLE_CONTEXT`, `keys::SHELL_MENU_ACCELERATORS` in `koopagit-core/src/settings.rs`.
- Accelerator removal drops a single `&` and keeps `&&`. Submenu labels keep their `&`.
- Clipboard flags are read on Windows only. `PATCHINCLIPBOARD` needs at least one item.
  `PATHINCLIPBOARD` is set for items and for a background click.
- `apply_clipboard_patch` keeps bytes up to the first NUL, writes `git<pid>-<nanos>.tmp`, and
  refuses an empty patch.
- Overlay lists: `%NAME%` everywhere; `$NAME` / `${NAME}` on Linux and macOS only. Unknown names
  stay as written.
- Every change ends with `cargo fmt --all --check`, `cargo clippy --workspace --all-targets
  --locked -- -D warnings` and `cargo test --workspace --locked`.

## Files

- `crates/koopagit-shell/src/menu.rs`: `Node::Item` alternate actions, `Keys`, `action_for`, new
  `Action` variants, DiffLater / ApplyPatch nodes, `submenu_label`, accelerator removal.
- `crates/koopagit-shell/src/actions.rs`: JSON keys, invoke kinds, `MenuQuery`, `query_menu`
  exits and flags, `apply_clipboard_patch`.
- `crates/koopagit-shell/src/selection.rs`: `AnalyseOptions` (clipboard flags, `simple_context`).
- `crates/koopagit-shell/src/pathfilter.rs`: environment expansion, `PathFilter::with_env`.
- `crates/koopagit-shell/src/bin/koopagit-shell.rs`: `invoke apply-clipboard-patch` from stdin,
  usage text.
- `crates/koopagit-shell/tests/status_cli.rs` (or a new test file beside it): the helper test.
- `crates/koopagit-core/src/settings.rs`: two new keys.
- `crates/koopagit-explorer/src/com.rs` and `Cargo.toml`: keys at the click, clipboard flags and
  patch, submenu label.
- `integrations/macos/FinderSync/FinderSync.swift`: per-item arrays, keys at the click.
- `integrations/nautilus/koopagit_nautilus.py`, `test_koopagit_nautilus.py`, `README.md`: GDK keys.
- `crates/koopagit-dialogs/src/settings/pages.rs`: drop the drag check box.
- `docs/divergences.md`: the rows the spec's Documentation section lists.

## Tasks

### Task 1: keys at the click and "Diff later"

Deliverable: menu items carry Shift and Ctrl actions, `/alternative` is chosen at the click on
Windows and macOS, and "Diff later" uses `HASDIFFLATER`, `forget-diff` and `diff-remembered`.
Spec: Part 1, Part 4, Decisions 1, 2 and 6; divergence row "Ctrl on macOS".
Files: `menu.rs`, `actions.rs`, `com.rs`, explorer `Cargo.toml`, `FinderSync.swift`,
`docs/divergences.md`.
Produces: `Keys { shift, ctrl }`; `Node::Item { label, help, action, shift_action, ctrl_action }`;
`Node::action_for(&self, Keys) -> &Action` (on an item); `Action::ForgetDiff`,
`Action::DiffRemembered(Invocation)`; invoke kind `diff-remembered`; `query_menu` sets
`HASDIFFLATER`.

### Task 2: Shift and Ctrl in Nautilus

Deliverable: the Nautilus extension reads GDK 4's modifier state when the menu opens and at the
click, with the always-extended fallback.
Spec: Part 2, Decision 3; divergence row "Shift and Ctrl in Nautilus"; README sentence.
Files: `koopagit_nautilus.py`, `test_koopagit_nautilus.py`, `README.md`, `docs/divergences.md`.
Produces: `_keys()` and `_choose_invoke(node, keys)` in the script.

### Task 3: the clipboard flags

Deliverable: `PATCHINCLIPBOARD` and `PATHINCLIPBOARD` are computed, and "Review/apply single
patch" applies a clipboard patch on Windows and through the helper.
Spec: Part 3, Decisions 4 and 5; divergence row "Clipboard patch and copied files".
Files: `actions.rs`, `selection.rs`, `menu.rs`, `bin/koopagit-shell.rs`, a helper test, `com.rs`,
explorer `Cargo.toml`, `docs/divergences.md`.
Produces: `MenuQuery { extended, patch_in_clipboard, paths_in_clipboard }` taken by `query_menu`;
`AnalyseOptions { extended, patch_in_clipboard, paths_in_clipboard, simple_context }` taken by
`analyse`; `Action::ApplyClipboardPatch { patchpath, wc }`; `apply_clipboard_patch(patch, args,
temp_dir, merge_exe) -> Result<(), String>`.

### Task 4: SimpleContext

Deliverable: with `SimpleContext` set, a selected directory skips the status lookup and counts as
a normal versioned folder when a repository was found.
Spec: Part 5, Decision 11.
Files: `selection.rs`, `actions.rs`, `koopagit-core/src/settings.rs`.

### Task 5: per-item NoContextPaths

Deliverable: `query_menu` drops matching items and a matching background folder, and builds the
menu of what remains.
Spec: Part 7, Decision 7.
Files: `actions.rs`.

### Task 6: ShellMenuAccelerators

Deliverable: `ShellMenuAccelerators=0` removes access keys from the top-level labels and the
submenu caption, keeping `&&`.
Spec: Part 6, Decision 8; divergence row "Accelerators".
Files: `menu.rs`, `actions.rs`, `com.rs`, `koopagit-core/src/settings.rs`, `docs/divergences.md`.
Produces: `MenuSettings::accelerators`, `ContextMenu::submenu_label`, `remove_access_keys(&str)`.

### Task 7: overlay path list variables

Deliverable: `OverlayIncludeList` / `OverlayExcludeList` entries expand environment variables.
Spec: Part 8, Decision 10; divergence row "Overlay path lists".
Files: `pathfilter.rs`, `docs/divergences.md`.
Produces: `PathFilter::with_env(include, exclude, lookup)`.

### Task 8: the drag check box

Deliverable: the Context Menu settings page no longer shows "Enable drag context menu".
Spec: Part 9, Decision 9; divergence row "Right-drag menu".
Files: `crates/koopagit-dialogs/src/settings/pages.rs`, `docs/divergences.md`.

## Spec coverage

Goal 1 and Part 3: Task 3. Part 4: Task 1. Goal 2 and Part 1: Task 1. Goal 3: Tasks 4 and 6.
Goal 4 and Part 7: Task 5. Goal 5 and Part 2: Task 2. Goal 6: Tasks 1 and 2. Goal 7 and Part 9:
Task 8. Goal 8 and Part 8: Task 7. Tests: each task. Documentation: the task that owns each row.

## To-dos

None. Nothing needs a person after the merge.
