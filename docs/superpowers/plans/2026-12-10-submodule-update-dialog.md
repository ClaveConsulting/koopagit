# Submodule Update dialog and Submodule Sync: task plan

## Goal

`/command:subupdate` opens TortoiseGit's Submodule Update dialog and runs the command line it builds.
`/command:subsync` runs upstream's command lines. The rules live in `koopagit-core` with unit tests.

## Spec

`docs/superpowers/specs/2026-12-09-submodule-update-the-dialog-with-path-li-design.md` (issue #85).
Section names below refer to it.

## Drift

The tree matches the spec's description. Two details the spec leaves open, settled by the tree:

- `bkpath` is not in `PATH_KEYS`, so `Invocation::get("bkpath")` is the way to read it (UTF-8 only).
- The select-all check box is `TriCheck` in `remote_widgets.slint`. It cycles itself, so the dialog
  ignores its own cycle and applies the spec's click rule from the row state it computes.

## Global constraints

- Product name in all text: "KoopaGit". Window title: `window_title(path, "Submodule Update")`.
- Captions exactly as in the spec: `Path:`, `Submodule Update Options`, `Initialize submodules (--init)`,
  `Recursive`, `Force`, `Remote tracking branch`, `No fetch`, `Merge`, `Rebase`,
  `Select/deselect all`, `Whole Project`, `OK`, `Cancel`. No Help button.
- Access keys: A select all, W whole project, I init, R recursive, F force, N no fetch, M merge,
  B rebase, T remote tracking branch.
- Settings keys: `TortoiseProc\SubmoduleUpdate\<WD>\<name>` with names `init` (default 1), `recursive`,
  `force`, `nofetch`, `merge`, `rebase`, `remote` (default 0); `History\SubmoduleUpdatePath\<WD>`
  (paths joined with `|`); `TortoiseProc\ShowWholeProject\<WD>` (default 0). `<WD>` is `workdir_key`.
- Window memory name: `SubmoduleUpdateDlg`.
- Error text: "Could not find Super-project" (caption "KoopaGit"); "Could not get submodule list.".
- Update arguments in fixed order: `submodule update --progress`, then `--init --recursive --force
  --no-fetch --merge --rebase --remote` for the checked options. No option excludes another.
- Sync: `submodule sync` for the root, `submodule sync -- <rel>` for another folder, no `--recursive`.
- Git work: reads use `gix`, the update and sync run through `git` in the progress dialog.
- Every task ends with `cargo fmt --all --check`, clippy with `-D warnings` and `cargo test --workspace`.

## File list

- `crates/koopagit-core/src/submodule.rs` (new): all window-free rules and their tests.
- `crates/koopagit-core/src/lib.rs`: exports `submodule`.
- `crates/koopagit-proc/src/main.rs`: probes `/bkpath:` before the current directory; dispatches to the new module.
- `crates/koopagit-dialogs/src/subupdate.rs` (new): `run`, `sync`, and the pure select-all and OK rules with tests.
- `crates/koopagit-dialogs/src/misc.rs`: remove `subupdate` and `subsync`.
- `crates/koopagit-dialogs/src/lib.rs`, `window.rs`: register the module and `names::SUBMODULE_UPDATE`.
- `crates/koopagit-ui/ui/subupdate.slint` (new), `dialogs.slint`: the `SubmoduleUpdateDialog` component and its export.
- `crates/koopagit-dialogs/tests/keyboard_misc.rs`: Enter, Escape and access keys for the new dialog.
- `docs/spec/spec-dialogs-2.md`: new section 9. `docs/divergences.md`: five rows.

## Tasks

### Task 1: the submodule rules in the core

Deliverable: `koopagit_core::submodule` with the command builders, path rules and submodule list,
all tested without a window. Spec: "Which repository the commands act on", "The path list",
"Which rows are checked", "The Submodule Update command line", "Submodule Sync", "Core", "Tests: Core".
Files: `submodule.rs`, `lib.rs`.
Interfaces: `superproject_root(&Path) -> Option<PathBuf>`; `start_folder(Option<&Path>, Option<&Path>,
&Path) -> PathBuf`; `path_filter(&Path, &[PathBuf]) -> Vec<String>`; `list(&Repo, &[String]) ->
Result<Vec<String>>` (index gitlinks plus `.gitmodules` paths, filtered, de-duplicated, naturally
sorted); `natural_cmp`; `wanted_paths`; `initially_checked`; `UpdateOptions` with upstream defaults
and `load`/`store` helpers on `Settings`; `update_commands(&UpdateOptions, &[String], bool) ->
Vec<Vec<String>>`; `sync_commands(&[String]) -> Vec<Vec<String>>`; settings key builders for the
option keys, the stored selection and Whole Project.

### Task 2: the launcher probes `/bkpath:`

Deliverable: a command with `/bkpath:` and no `/path:` finds its repository at `/bkpath:` first.
Spec: "The launcher probes `/bkpath:`", "Launcher", "Tests: Launcher".
Files: `crates/koopagit-proc/src/main.rs` (a small pure function for the probe list, with a test
that uses a temporary repository and a current directory outside any repository).
`Context.paths` stays empty. Produces: the probe-list function only; no interface for other tasks.

### Task 3: the Submodule Update dialog, Submodule Sync and the docs

Deliverable: the dialog, the progress run with bisect buttons, the new sync command lines, and the docs.
Spec: "The Submodule Update dialog", "Buttons after the run", "Submodule Sync", "Dialog",
"Tests: Dialogs", "Documentation", Decisions 1, 2, 5, 6.
Files: `subupdate.rs`, `subupdate.slint`, `dialogs.slint`, `misc.rs`, `lib.rs`, `window.rs`,
`main.rs` dispatch, `keyboard_misc.rs`, `spec-dialogs-2.md`, `divergences.md`.
Behaviour to build: the start folder and superproject root come from the core; a missing
superproject shows the error and returns failure; the repository is reopened at the superproject
root; the list, preselection and Select/deselect all follow the spec (refill on Whole Project
change, which loses hand changes); OK is enabled only when a row is checked; OK stores the seven
options and the checked paths and runs `update_commands` in the progress dialog; bisect buttons
appear only after success when `BISECT_START` exists in the git folder. Sync builds its commands from
the folder paths and runs them with title `Submodule Sync`.
Interfaces: `subupdate::run`, `subupdate::sync`, pure functions for the select-all state, the
click result and the OK state.

## Spec walk

Every spec section maps to a task: "Which repository" and the path rules to Tasks 1 and 3, the
`/bkpath:` rule to Task 2, the dialog layout, title, list, Whole Project, options and buttons to
Task 3, the command lines to Tasks 1 and 3, Sync to Tasks 1 and 3, documentation to Task 3,
decisions 3, 4 and 7 to Tasks 1 and 2. To-dos: none.
