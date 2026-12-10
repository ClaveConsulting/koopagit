# Commit dialog: View Patch pane and "Show diff to last commit" — task plan

## Goal

Add a shared, coloured patch pane with a find bar to Changed Files and the Commit dialog, and add
the "Show diff to last commit" check box to the Commit dialog's amend mode.

## Spec

`docs/superpowers/specs/2026-12-10-commit-dialog-view-patch-pane-and-show-d-design.md`. Parts 1 to 4
are cited below as "Part n".

## Drift

- The spec says `FileListMenu` "gets a `set_on_selection` hook as the Changed Files menu has today".
  The hook lives on `ChangedFilesMenu` in `filediff.rs`, not on `FileListMenu`. I add the same hook
  to `FileListMenu` and leave the Changed Files one alone.
- `commit::plan_index` already takes `amend_base`, but `commit.rs` passes `amend` to it. I pass the
  new `amend_base` rule instead. `can_commit` already has the `amend_diff_last` parameter.
- The spec's `PatchReq` carries `args` and `paths`. Changed Files builds `args` with its existing
  `patch_args` called with no paths, then `patch_text` adds `--` and the path chunks.
  `patch_args` keeps its `--` and path parameters only for the tests it already has, so I change it to
  return the args without `--` and without paths.

- The spec says the pane handles Alt+P before the dialog's access keys. The dialog's key handler runs
  first (capture order), so the dialog now steps aside for Alt+N, Alt+P and Alt+C while the pane has
  the focus (`PatchPane.focused`).
- `commit_patch_paths` also takes the selected row numbers, because the rule needs them.
- `PatchPaneCtl::new` also takes the `Git` it runs and the "hide the pane" handler.
- `PatchPaneView` is not exported from `dialogs.slint` (Slint warns about a component that is not a
  window); tests drive the `PatchPane` global.
- `ViewerKeys` moved to `diffpane.slint` so the pane can use it.
- The live test is `commit_patch_live.rs`: the testing backend allows one event-loop test per binary.

## Global constraints

- Cap 256 KiB, cut note and 100 ms delay unchanged (Part 1).
- Fonts: `UDiffFontName` / `UDiffFontSize`, defaults "Cascadia Code", 13.
- Find keys: Ctrl+F, F3 / Alt+N, Shift+F3 / Alt+P, Esc, Alt+C. Alt keys follow `KeyboardPrefs.access-keys`.
- Find does not wrap, is a plain substring search, and counts columns in characters.
- Git config `tgit.commitshowpatch`, written on a background thread; window extra `PatchDlgWidth`
  (default 480 px); left column minimum 560 px, pane minimum 300 px.
- Rule `amend_base = amend && !amend_diff_last`; empty tree `4b825dc642cb6eb9a060e54bf8d69288fbee4904`.
- Every change ends with `cargo fmt --check`, clippy `-D warnings` and `cargo test` on the workspace.

## File list

- `crates/koopagit-ui/ui/patchpane.slint` (new): `UDiffLine`, the `PatchPane` global, `PatchPaneView`.
- `crates/koopagit-ui/ui/viewers.slint`: import and re-export `UDiffLine`.
- `crates/koopagit-ui/ui/dialogs.slint`: export `PatchPane`, `PatchPaneView`.
- `crates/koopagit-ui/ui/filediff.slint`: use `PatchPaneView`; drop `patch-text`.
- `crates/koopagit-ui/ui/commit.slint`: patch link, splitter and pane; amend-diff check box.
- `crates/koopagit-dialogs/src/patchpane.rs` (new): `PatchReq`, `patch_text`, `PatchPaneCtl`, `find_match`.
- `crates/koopagit-dialogs/src/filediff.rs`: build `PatchReq`, use `PatchPaneCtl`.
- `crates/koopagit-dialogs/src/filelist_actions.rs`: `FileListMenu::set_on_selection`.
- `crates/koopagit-dialogs/src/commit.rs`: `amend_base`, `has_parent`, `diff_base`, patch wiring, config.
- `crates/koopagit-dialogs/src/lib.rs`: register the module.
- `crates/koopagit-dialogs/tests/keyboard_patch.rs` (new): find-bar keys in both dialogs, live test.
- `docs/divergences.md`: the three divergence entries of Part 4.

## Tasks

### Task 1: the shared patch pane and Changed Files

Deliverable: a coloured patch pane with a find bar, used by Changed Files in place of its text box.
Spec: Part 1, the Changed Files section, the `find_match`, `patch_text` and keyboard tests, the first
divergence of Part 4. Files: `patchpane.slint`, `viewers.slint`, `dialogs.slint`, `filediff.slint`,
`patchpane.rs`, `filediff.rs`, `lib.rs`, `keyboard_patch.rs`, `docs/divergences.md`.
Produces: `PatchPane` and `PatchPaneView` (with `focused`); `PatchReq { args, paths }`;
`PatchPaneCtl::new(c, settings, on_close)`, `request(make)`, `clear()`; and `find_match`.

### Task 2: "Show diff to last commit"

Deliverable: the check box in amend mode and one base rule for the list, counts, diffs, index
preparation and OK rule. Spec: Part 3 and its tests. Files: `commit.slint`, `commit.rs`,
`filelist_actions.rs` (`set_amend` receives `amend_base`), `keyboard_patch.rs` (the "not in the dialog
until amend" test).
Produces: `LoadRequest.amend_base`, `Loaded.has_parent` and `Loaded.amend_base`,
`diff_base(has_head, amend_base)`, and the Commit property `amend-diff-last`.

### Task 3: the Commit dialog's patch pane

Deliverable: "View Patch>>" / "Hide Patch<<" with the pane, its remembered state and width, and the
Alt+N, Alt+P and Esc rules. Spec: Part 2, the second and third divergences of Part 4, the Commit
keyboard tests and the live test. Files: `commit.slint`, `commit.rs`, `filelist_actions.rs`,
`keyboard_patch.rs`, `docs/divergences.md`.
Produces: `commit_patch_args`, `commit_patch_paths`, `FileListMenu::set_on_selection`.
