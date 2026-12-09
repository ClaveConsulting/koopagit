# Plan: Browse References, Repository Browser and RefLog without quadratic work or blocking git calls (#34)

## Goal

Browse References, the Repository Browser, the RefLog and "Delete remote tags" stay responsive with tens of thousands of refs and an 80,000-file tree, and show the same lists in the same order.

## Spec

`docs/superpowers/specs/2026-12-09-browse-references-repository-browser-ref-design.md`. The plan cites its sections and does not restate them.

## Drift

- None that changes the design. The tree matches the spec's table of "What happens today".
- `Git::command` passes `--end-of-options` through `compat_args`, which drops it for `checkout` on git older than 2.44. The one-call revert keeps the same argument list, so this adaptation applies to it as it does today.

## Global constraints

- Lists keep their entries and order. The only change is Decision 2: ref folders sort by path components.
- Notice texts stay exact: `"<rev>" is invalid.` plus the error; `<n> files reverted to <rev>.`; `Failed to checkout file "<path>" of revision <rev> to "<dest>".` plus git's error text.
- "Delete remote tags" status text: `Loading...` while a request runs, then `<n> tag(s)` or git's error text.
- `ls-remote` runs as `git ls-remote --tags -- <remote>`.
- Revert runs `git checkout --pathspec-from-file=- --pathspec-file-nul --end-of-options <rev> --` with NUL-ended paths on standard input.
- Save as writes to `.<file name>.koopagit-<process id>.tmp` in the destination's folder, then renames it.
- `ListCombo` and `EditCombo` popups: at most 12 rows of 22 px, rows built by a `ListView`.
- Product name stays "KoopaGit". Identifiers stay lowercase `koopagit`.
- `verify` must pass: `cargo fmt --all --check`, clippy with `-D warnings`, `cargo test --workspace --locked`.

## File list

- `crates/koopagit-dialogs/src/refbrowse.rs`: the ref folder tree builder; "Delete remote tags" on a `LatestWorker`; tests.
- `crates/koopagit-core/src/extras.rs`: `TreeEntry::has_subfolders`, `Repo::tree_id`, `Repo::tree_level`, `Repo::save_blob`, `Repo::parent_summaries`; the old whole-tree listing removed; tests.
- `crates/koopagit-core/src/git_cli.rs`: `Git::output_with_input`.
- `crates/koopagit-dialogs/src/repobrowser.rs`: state cached per folder level, `visible_nodes` over levels, one-call Revert, streamed Save as; tests.
- `crates/koopagit-dialogs/src/reflog.rs`: Revert and the merge submenus read parents in-process.
- `crates/koopagit-ui/ui/remote_widgets.slint`: the new `ListCombo`; `EditCombo`'s popup as a `ListView`.
- `crates/koopagit-ui/ui/refbrowse.slint`: the RefLog "Ref:" box uses `ListCombo`.
- `crates/koopagit-dialogs/tests/keyboard_log.rs`: the RefLog "Ref:" box with 10,000 items.
- `docs/divergences.md`: two rows in "Log, RefLog, Browse References, Reset".

## Tasks

### Task 1: the Browse References folder tree

Deliverable: `tree_nodes` builds the tree with a parent set and component order, in `O(n log n)`.

Spec: "Browse References", first two bullets; Decisions 1 and 2; "Tests", `refbrowse.rs` bullets.

Files: `refbrowse.rs`.

Produces: `tree_nodes(&[String]) -> Vec<TreeNode>` with the same signature. Tests: the nested-folder test, the 20,000-ref test, and the existing `tree_folders_and_visibility` unchanged.

### Task 2: "Delete remote tags" off the UI thread

Deliverable: the tag list loads on a `LatestWorker`; opening and F5 each submit a request, the status reads `Loading...` and the list clears until the answer arrives.

Spec: "Browse References", the "Delete remote tags" bullet; Decisions 6 and 11; "Documentation", the first row.

Files: `refbrowse.rs`, `docs/divergences.md`.

Produces: no new interface. The worker's request is `()`, and its message is the `ls-remote` result. No test drives the worker (spec "Tests", last paragraph); `parse_remote_tags` stays tested.

### Task 3: the Repository Browser reads one folder at a time

Deliverable: the browser lists folders on demand with `gix` from the tree id resolved at load, and the tree view costs the number of visible rows.

Spec: "Repository Browser", "Core" and "Dialog state"; Decisions 3, 4 and 5; "Tests", the `repobrowser.rs` bullet and the `tree_level` bullet.

Files: `extras.rs`, `repobrowser.rs`.

Produces: `TreeEntry::has_subfolders: bool`; `Repo::tree_id(rev: &str) -> Result<String>`; `Repo::tree_level(tree: &str, dir: &str) -> Result<Vec<TreeEntry>>`; `visible_nodes(levels: &HashMap<String, Vec<TreeEntry>>, expanded: &BTreeSet<String>) -> Vec<Node>`. Removes `tree_entries`, `parse_ls_tree`, `children` and the `tree_listing` test. `State` gets `tree` and `levels`, loses `entries` and `items`.

### Task 4: Repository Browser Revert and Save as

Deliverable: Revert of several items is one `git checkout` with the paths on standard input, and Save as streams git's output into a temporary file that replaces the destination on success.

Spec: "Revert", "Save as"; Decisions 7 and 8; "Tests", the `save_blob` and one-call revert bullets; "Documentation", the second row.

Files: `git_cli.rs`, `extras.rs`, `repobrowser.rs`, `docs/divergences.md`.

Produces: `Git::output_with_input(args, input: &[u8]) -> Result<GitOutput>`; `Repo::save_blob(rev: &str, path: &str, dest: &Path) -> Result<()>`, whose error for a failed `git show` carries git's error text; `revert_args(rev: &str) -> Vec<String>` and `revert_input(paths) -> Vec<u8>` helpers in `extras.rs`, shared by the dialog and its test.

### Task 5: RefLog parents in-process

Deliverable: RefLog Revert and the merge submenus read parents with `gix` and start no git process for it.

Spec: "RefLog", first three bullets; Decision 9; "Tests", the `parent_summaries` bullet.

Files: `extras.rs`, `reflog.rs`.

Produces: `Repo::parent_summaries(rev: &str) -> Result<Vec<(String, String)>>`. `parent_labels` takes a `&Repo`. The existing `merge_parents` test still passes.

### Task 6: drop-down lists that build only visible rows

Deliverable: the `ListCombo` widget, the RefLog "Ref:" box using it, and `EditCombo`'s popup as a `ListView`.

Spec: "RefLog", the "Ref:" bullet; "Drop-down widgets"; Decision 10; "Tests", the `keyboard_log.rs` bullet.

Files: `remote_widgets.slint`, `refbrowse.slint`, `keyboard_log.rs`.

Produces: `ListCombo` with `model: [string]`, `current-index` (in-out), `current-value` (out), `selected(string)`.

## Spec coverage

- Goal table, row 1: Task 1. Rows 2 and 3: Task 3. Row 4: Task 2. Row 5 and 6: Task 4. Row 7: Task 5. Row 8: Task 6.
- "Browse References": Tasks 1 and 2. The `is_ancestor` check is out of scope and stays.
- "Repository Browser": Core and Dialog state in Task 3; Revert and Save as in Task 4.
- "RefLog": Task 5, and the "Ref:" box in Task 6.
- "Drop-down widgets": Task 6.
- "Tests": each bullet sits with the task that builds its code.
- "Documentation": the first row in Task 2, the second in Task 4.
- "To-dos": none.
