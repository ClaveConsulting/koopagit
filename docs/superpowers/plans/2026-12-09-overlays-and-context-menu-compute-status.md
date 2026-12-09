# Overlays and context menu: compute status once per repository — task plan

**Goal:** an overlay query or a context-menu query runs one status per repository involved, not one
per path, with the same overlays and menu flags as before (except Decision 5).

**Spec:** `docs/superpowers/specs/2026-12-09-overlays-and-context-menu-compute-status-design.md`

## Drift

- Part 2, item 4 says a path with invalid UTF-8 "does not exist, so it gets `none`, as a missing
  path does today". Today a missing path whose folder lies in a work tree gets `normal` (no status
  entry, so a file is Normal), and `none` only when its folder is in no work tree. The build keeps
  today's rule for missing paths, which is the spec's stated intent ("as a missing path does
  today"). The integration test asserts the output of a missing path in a non-repository folder.
- Part 3, item 2: `admin_dir_mask` already sets `INVERSIONEDFOLDER` for every path whose repository
  was found, so the parent search only matters when the search for the first item failed. The
  build searches the parent (without opening a repository) only for a folder whose own search
  failed. A file's search already started at its parent, so its failure answers the parent too.
- Part 1, item 1: `gix::discover::upwards` returns the repository's location. Opening it goes
  through `gix::discover` on the found work tree, which applies the same trust rules and finds the
  `.git` entry at once. That is still one open per distinct repository.
- Part 1, item 2 asks for `:(literal)<rel>`. The build uses `:(top,literal)<rel>`: gix reads a
  pathspec relative to the current folder when that folder lies inside the work tree, and `top`
  anchors it to the root. With the current folder outside the work tree, both read the same.

## Global constraints

- Output format of `status` stays `<overlay-id>\t<path>`, one line per input path, input order,
  duplicates included, `none` when no overlay applies.
- `overlay_for_path(path, s)` keeps its signature (Explorer uses it). Explorer, Nautilus and
  Finder code do not change.
- `Repo::path_status`, `Repo::path_status_with` and `Repo::index_flags` keep their signatures.
- No cache process is added.
- Pathspecs are literal: `:(literal)<rel>`; the root among the paths means no pathspec.
- Untracked files use `UntrackedFiles::Collapsed`; ignored entries use
  `EmissionMode::CollapseDirectory`.
- `--stdin`: NUL-separated when the input holds a NUL, else newline-separated with a `\r` before
  a newline dropped; empty entries skipped; lossy UTF-8; without `--stdin` stdin is never read.
- Help text sentence, verbatim: "With --stdin, paths are read from standard input, separated by
  NUL when the input contains one, else by newlines."
- `--help`, `-h`, `help` print usage to stdout and succeed; other unknown commands print to stderr
  and fail.
- A versioned folder in the context menu is Conflicted or Normal, never Added, Deleted or Modified.
- Every change passes `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked
  -- -D warnings` and `cargo test --workspace --locked`.

## File list

- `crates/koopagit-core/src/repo.rs`: `Grouped`, `Repo::discover_grouped`, `Repo::locate_work_tree`.
- `crates/koopagit-core/src/status.rs`: `PathState`, `Repo::path_states`, the shared status
  collector, index prefix lookups, `path_status_with` on top of `path_states`, and
  `Repo::folder_status` for the context menu.
- `crates/koopagit-core/src/lib.rs`: re-export of the new types if the crate re-exports `Repo`.
- `crates/koopagit-shell/src/overlay.rs`: `overlays_for_paths`, `overlay_for_path` as a wrapper.
- `crates/koopagit-shell/src/bin/koopagit-shell.rs`: batched `status`, `--stdin`, help.
- `crates/koopagit-shell/tests/status_cli.rs`: integration test of the built binary.
- `crates/koopagit-shell/src/selection.rs`: one `Repo` per query side, submodule check once,
  folder status from the index.
- `docs/divergences.md`: "Status cache" row.
- `CHANGELOG.md`: two entries under Unreleased.

## Tasks

### Task 1: batched status in the core

Deliverable: `koopagit-core` can group paths by work tree with one search per start folder and one
open per repository, and can compute many paths' states with one status run and one index load.
Implements Design Part 1 (items 1 to 3) and Tests 1 to 3.

Files: `repo.rs`, `status.rs` (and `lib.rs` if needed).

Interfaces produced:
- `Repo::locate_work_tree(dir: &Path) -> Option<PathBuf>`: the canonical work tree found by an
  upward search from `dir`, without opening a repository; `None` for no repository or a bare one.
- `Grouped { repos: Vec<(Repo, Vec<usize>)>, outside: Vec<usize> }` and
  `Repo::discover_grouped(paths: &[PathBuf]) -> Grouped`.
- `PathState { status: WcStatus, assume_valid: bool, skip_worktree: bool }` and
  `Repo::path_states(&self, paths: &[PathBuf], unversioned_as_modified: bool) -> Result<Vec<PathState>>`.
- `path_status_with` calls `path_states` with one path; `has_tracked_under` becomes a prefix
  lookup on a loaded index (`prefixed_entries`), shared with Task 3.

The status collector is shared with `Repo::status` (same entry folding), but also records which
untracked or ignored entries are collapsed folders. The fold for each path takes its exact entry,
the range of sorted entries under `rel/`, and any collapsed folder among its ancestors.

### Task 2: overlays and the `status` command

Deliverable: `koopagit-shell status` computes every path's overlay with one status run per
repository, and accepts the path list on stdin; `--help` works.
Implements Design Part 2 (items 1 to 5), Test 4, and the CHANGELOG entry for `--stdin`.

Files: `overlay.rs`, `bin/koopagit-shell.rs`, `tests/status_cli.rs`, `CHANGELOG.md`.

Interfaces produced: `overlay::overlays_for_paths(paths: &[PathBuf], s: &OverlaySettings) ->
Vec<Option<Overlay>>`; `overlay_for_path` returns its single result. The stdin parser is a small
private function in the binary, tested through the integration test.

### Task 3: the context menu

Deliverable: `selection::analyse` discovers each query side once, runs the submodule check at most
once per repository, and takes a folder's status from the index.
Implements Design Part 3 (items 1 to 6), Test 5, the divergences row and the CHANGELOG entry for
faster overlays and context menus.

Files: `status.rs` (`Repo::folder_status(&self, path) -> Result<WcStatus>`: root or folder with
tracked files gives Conflicted when an index entry under it has a stage above 0, else Normal; a
folder with no tracked files falls back to `path_status`), `selection.rs`, `docs/divergences.md`,
`CHANGELOG.md`.

Inside `selection.rs`: a per-repository context holds the `Repo` and a lazily computed submodule
answer; the background reuses the first item's context when it lies in the same work tree (its
canonical path is under the work tree and no folder between them has a `.git` entry).
`inaccessible` takes whether the search already failed instead of searching again.

## Spec coverage

- Part 1 items 1 to 3, Tests 1 to 3: Task 1.
- Part 2 items 1 to 5, Test 4: Task 2.
- Part 3 items 1 to 6, Test 5: Task 3.
- Docs (divergences, CHANGELOG): Tasks 2 and 3.
- To-dos: none.
