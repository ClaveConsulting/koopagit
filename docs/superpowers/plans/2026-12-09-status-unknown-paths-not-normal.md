# Status: unknown paths must not report Normal — task plan

**Goal:** An empty unversioned folder, a nonexistent path, a folder of only ignored content and a failed status stop reporting Normal in the overlays and the context menu.

**Spec:** `docs/superpowers/specs/2026-12-09-status-an-empty-unversioned-folder-a-non-design.md` (Parts 1 to 3, Tests, Docs).

## Drift

None found. The tree at `main` (cd7a2e6) matches the spec's description: `Repo::path_states` folds no entry to Normal, and `selection::analyse` falls back to Normal in two places. `admin_dir_mask` already sets `FOLDERINGIT`, and `analyse` only clears `INGIT` for a status that is not versioned, so Part 3 needs no code.

## Global constraints

- Product name is "KoopaGit" in user-visible text; identifiers stay lowercase `koopagit`.
- TortoiseGit is the spec: a folder with only ignored content, or with both untracked and ignored files, is Unversioned unless an ignore rule matches the folder or a folder above it, then Ignored.
- A nonexistent path with no index entry at it or under it is `WcStatus::None`, both flags false.
- A missing tracked file or folder stays Deleted. A missing skip-worktree file stays Normal with `skip_worktree` set.
- The exclude stack is built at most once per `path_states` call, and only when a folder with nothing tracked under it needs it.
- Pathspecs, grouping and the single status run do not change.
- A failed status in the menu is `WcStatus::None`, not Normal.
- Shell extensions and `menu.rs` do not change.
- Verify with `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked`.

## File list

- `crates/koopagit-core/src/status.rs`: new folder and nonexistent-path rules in `Repo::path_states`, an ignore check helper, updated doc comments, updated `reference_status`, new and changed unit tests.
- `crates/koopagit-shell/src/selection.rs`: the two status fallbacks become `WcStatus::None`, with new unit tests.
- `crates/koopagit-shell/src/overlay.rs`: new unit tests for empty folder, nonexistent path and a broken index.
- `crates/koopagit-shell/tests/status_cli.rs`: CLI tests for `unversioned` and `none`.
- `docs/divergences.md`: the "Status cache" row notes the failed-status behaviour.

## Tasks

### Task 1: folder and path rules in core status

Deliverable: `Repo::path_states` (and so `path_status`, `path_status_with` and `folder_status`) reports Unversioned for an empty folder or a folder with only ignored content, Ignored for a folder matched by an ignore rule, and None for a nonexistent path.
Spec sections: Part 1, Tests for `status.rs`.
Files: `crates/koopagit-core/src/status.rs`.
Produces: a private helper that answers whether a folder, or a folder above it inside the work tree, is ignored, using one exclude stack per call. No public API change.

### Task 2: the context menu with a failed status

Deliverable: the first item and the background folder get no status when the status query fails, so the item gets the menu of a non-versioned item. An empty folder, a nonexistent file and a failed status each have a unit test. Overlay and CLI tests show the new core results end to end.
Spec sections: Part 2, Part 3, Tests for `selection.rs`, `overlay.rs` and `status_cli.rs`.
Files: `crates/koopagit-shell/src/selection.rs`, `crates/koopagit-shell/src/overlay.rs`, `crates/koopagit-shell/tests/status_cli.rs`.
Produces: nothing for later tasks.

### Task 3: divergence note

Deliverable: the "Status cache" row in `docs/divergences.md` records that a failed status gives the item no status, while upstream's Shell modes use Normal.
Spec sections: Docs.
Files: `docs/divergences.md`.
Produces: nothing.

## Spec walk

Part 1 and its tests: Task 1. Part 2: Task 2. Part 3: Task 2 (verified through the menu test, no code). Docs: Task 3. To-dos: none.
