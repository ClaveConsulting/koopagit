# Commit dialog: staging support and partial (hunk) staging — task plan

**Goal:** the Commit dialog gets upstream's "Staging support (EXPERIMENTAL)" mode: index-aware
check boxes, Partial Staging and Partial Unstaging in the patch pane, and a commit of the index
as it is.

**Spec:** `docs/superpowers/specs/2026-12-10-commit-dialog-staging-support-and-partia-design.md`

## Drift

- `diff_base`, `amend_base` and `EMPTY_TREE` live in `koopagit-dialogs/src/commit.rs`, not in
  `koopagit_core::commit`. The core functions take `base` as a string, as the spec's signatures
  already do, and the dialog passes `diff_base(..)`.
- `HintStagingMode` is already in the stored-decisions list of `spec-settings-remote.md` and in
  `settings/pages.rs`. Nothing to add there.
- `patchpane::patch_text` returns a `String`. It becomes a function that returns the raw bytes and
  whether the patch is complete, so the pane can parse bytes. Changed Files uses the same path.
- The hint message box uses `msgbox::ask_remembered` (which wraps `ask_async_with_check` and
  stores the button's value 1 under `HintStagingMode`), the existing helper for this pattern.

## Global constraints

- Mode off (the default) behaves exactly as today: same list marks, same index plan, same
  "View Patch>>".
- Git config key `tgit.commitstagingsupport`; `tgit.commitshowpatch` as today.
- Check box text "Staging support (EXPERIMENTAL)". Links "Partial Staging>>", "Hide Staging<<",
  "Partial Unstaging>>", "Hide Unstaging<<".
- Strip titles "View Patch - index to working tree" and "View Patch - HEAD to index". Buttons
  "Stage selected lines", "Stage selected hunks", "Unstage selected lines",
  "Unstage selected hunks".
- Errors: "Invalid selection.\n\nSelect at least one added or removed line.", "Error staging
  file", "Error unstaging file:\n" + git's text.
- Cut note in staging modes: "[The patch is longer than 256 KiB and was cut here. Use the check
  box to stage or unstage the whole file.]". Placeholder "Select a file in the list.".
- Hunks and lines are built from the diff's bytes; no line is decoded and encoded again.
- Staging diff options: `-c diff.suppressBlankEmpty=false diff --no-color --no-ext-diff
  --no-textconv --no-relative -U3 --src-prefix=a/ --dst-prefix=b/` (+ `--cached <base>` to
  unstage). Apply: `apply --cached` (+ `-R`), patch on standard input.
- Base: `HEAD~1` while amending without "Show diff to last commit", else `HEAD`, the empty tree
  without a commit.
- Git commands of the dialog run off the UI thread, one staging batch at a time.

## File list

- `crates/koopagit-core/src/textfile.rs`: `split_lines`.
- `crates/koopagit-core/src/git_cli.rs`: `Capped.bytes`.
- `crates/koopagit-core/src/staging.rs` (new): patch parsing, hunk and line patches, staging
  state, `staged_paths`, whole-file commands, diff and apply arguments, unit and scratch-repo
  tests.
- `crates/koopagit-core/src/lib.rs`: the module.
- `crates/koopagit-dialogs/src/filelist.rs`: `Item.staging`, `FileRow.partial`.
- `crates/koopagit-dialogs/src/filelist_actions.rs`: Space clears `partial` on the rows it flips.
- `crates/koopagit-dialogs/src/commit.rs`: the mode, its load, its batches, its commit, the
  partial links and the pane's staging commands.
- `crates/koopagit-dialogs/src/patchpane.rs`: bytes, parsed patch, staging mode, selection,
  `patch_for_staging`, `request_keeping_scroll`, `cut_note`.
- `crates/koopagit-dialogs/src/filediff.rs`: `PatchReq.cut_note`.
- `crates/koopagit-ui/ui/common.slint`: `FileRow.partial`, the square, `checks-enabled`.
- `crates/koopagit-ui/ui/commit.slint`: the new row, the check box, the links.
- `crates/koopagit-ui/ui/patchpane.slint`: strip, selection, context menu, keys.
- Other `Item { .. }` and `FileRow { .. }` constructions: the new fields.
- Tests: `crates/koopagit-dialogs/tests/commit_layout.rs`, `keyboard_patch.rs`, new
  `commit_staging_live.rs`.
- Docs: `docs/spec/spec-dialogs.md` (§2.1 item 15 and the "Staging support" paragraph),
  `docs/divergences.md` (six rows).

## Tasks

### Task 1: the staging patch logic

Deliverable: `koopagit_core` parses a patch from its bytes and builds hunk and line patches to
apply. Spec: Part 1 "Byte-exact lines", "Raw patch bytes", "Parsing a patch", "Building the patch
to apply"; Tests (split_lines, parse, hunks_patch, lines_patch). Files: `textfile.rs`,
`git_cli.rs`, `staging.rs`, `lib.rs`. Produces `textfile::split_lines(&[u8]) -> Vec<Line>`,
`Capped.bytes: Vec<u8>`, `staging::{LineKind, Hunk, Patch, Patch::parse(&[u8]) -> Patch,
Direction, hunks_patch(&Patch, usize, usize) -> Option<Vec<u8>>, lines_patch(&Patch, usize,
usize, Direction) -> Option<Vec<u8>>}`.

### Task 2: staging state and git commands

Deliverable: `koopagit_core::staging` reads staged and unstaged paths, builds the whole-file
stage and unstage commands and the diff and apply arguments, proven on a scratch repository.
Spec: Part 1 "Staging state", "Whole-file commands", "Diff and apply command lines"; Tests
(staging_state, stage_commands, args, scratch repository with LF and CRLF). Files: `staging.rs`.
Produces `Staging {NotStaged, Partial, Staged}`, `staging_state(&str, bool, &HashSet<String>,
&HashSet<String>) -> Staging`, `Repo::staged_paths(&str, &[String]) -> Result<(HashSet<String>,
HashSet<String>)>`, `stage_commands(&[CommitRow], bool, &str, bool) -> Vec<Vec<String>>`,
`staging_diff_args(Direction, &str) -> Vec<String>`, `apply_args(Direction) -> Vec<String>`.

### Task 3: the staging check box, list and commit

Deliverable: with "Staging support (EXPERIMENTAL)" on, the list shows the index (checked,
square, empty), a click, Space or a "Check:" link stages or unstages whole files in a background
batch, and Commit commits the index as it is; "View Patch>>" moves to the new row. Spec: Part 2
"The check box", "Layout", "The list", "Checking and unchecking rows", "Commit"; Upstream
behaviour (to `spec-dialogs.md`); Part 3 rows "unstaging while amending" and "row state after a
stage or unstage"; Tests (`load_items` with staging, the partial click, the links' presence).
Files: `filelist.rs`, `filelist_actions.rs`, `commit.rs`, `common.slint`, `commit.slint`, other
`Item` and `FileRow` sites, `commit_layout.rs`, `docs/spec/spec-dialogs.md`,
`docs/divergences.md`. Produces Slint `staging-support`, `staging-toggled()`, `staging-busy`,
`FileRow.partial`, `FileList.checks-enabled`, `patch-mode`, `partial-staging(int)`; the links
show and open the pane in modes 1 and 2 showing the staging diff, read-only until Task 4.

### Task 4: partial staging in the patch pane

Deliverable: in stage and unstage mode the pane's lines can be selected and "Stage/Unstage
selected lines/hunks" (strip buttons and context menu) apply the patch with `git apply --cached`
and refresh the row and the pane. Spec: Part 2 "The patch pane in staging mode", "Selecting
lines", "Running a staging command", "Shared pane changes"; Part 3 remaining rows; Tests (enable
rule, `patch_for_staging`, pane selection and strip, live test). Files: `patchpane.rs`,
`patchpane.slint`, `filediff.rs`, `commit.rs`, `keyboard_patch.rs`, `commit_staging_live.rs`,
`docs/divergences.md`. Produces `PatchPaneCtl::{set_staging, on_stage, patch_for_staging,
request_keeping_scroll}`, `PatchReq.cut_note`.

## Spec coverage

Goal items 1, 5: Task 3. Item 2: Tasks 1, 2, 4. Item 3: Task 3. Item 4: Tasks 3 (pane modes
show the two diffs) and 4. Upstream behaviour: Task 3. Part 1: Tasks 1, 2. Part 2: Tasks 3, 4.
Part 3: Tasks 3, 4. Tests: in each task. To-dos: none.
