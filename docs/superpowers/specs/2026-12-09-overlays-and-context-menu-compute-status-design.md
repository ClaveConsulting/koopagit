# Overlays and context menu: compute status once per repository, not once per path

Issue: #30

## Goal

An overlay query or a context-menu query costs one repository status per repository involved,
not one per path. The overlays and menu flags a person sees stay the same, with one exception
that moves KoopaGit closer to TortoiseGit (Decision 5).

Today (line numbers from 7b9fe6d, unchanged on `main`):

- `koopagit-shell status <paths...>` calls `overlay_for_path` once per path
  (`crates/koopagit-shell/src/bin/koopagit-shell.rs:50-55`). Each call runs `Repo::discover`,
  then `Repo::path_status_with`, then `Repo::index_flags`
  (`crates/koopagit-shell/src/overlay.rs:140-161`).
- `path_status_with` (`crates/koopagit-core/src/status.rs:243-308`) runs a full status with
  every untracked file and every ignored file listed one by one. It then filters with a new
  `format!("{rel}/")` string per entry, and `has_tracked_under` scans the whole index, up to twice.
  `index_flags` loads the index a second time.
- `selection::analyse` (`crates/koopagit-shell/src/selection.rs:95-184`) runs `path_status` on the
  first item and on the background folder. For a folder or the work-tree root, that is a full
  recursive status, only to set a few flags. One query calls `Repo::discover` up to six times,
  and `is_submodule_root` runs twice for the same repository.

Out of scope: the Windows Explorer extension (`crates/koopagit-explorer`), the Nautilus script
(`integrations/nautilus`) and the Finder extension (`integrations/macos`). Their code does not
change. Explorer keeps calling `overlay_for_path` with the same signature. No cache process is
added (`docs/divergences.md`, "Status cache" row, stays true).

## Design

### Part 1: one status run per repository (core)

New public API in `koopagit-core`.

1. **`Repo::discover_grouped(paths: &[PathBuf]) -> Grouped`** in `crates/koopagit-core/src/repo.rs`.
   `Grouped` has `repos: Vec<(Repo, Vec<usize>)>` (each repository with the indices of the input
   paths that belong to it, in input order) and `outside: Vec<usize>` (paths in no work tree).
   - Each path gets the same work tree that `Repo::discover(path)` gives it today. The search
     starts at the path itself for a folder and at its parent for anything else.
   - The search for a repository runs once per distinct start folder, so the files of one folder
     share one search. It finds the repository's location without opening it
     (`gix::discover::upwards`, with the same trust handling `gix::discover` applies).
   - Each distinct repository is opened once. Two start folders that lead to the same work tree
     share one `Repo`.
2. **`Repo::path_states(&self, paths: &[PathBuf], unversioned_as_modified: bool) -> Result<Vec<PathState>>`**
   in `crates/koopagit-core/src/status.rs`. `PathState` is
   `{ status: WcStatus, assume_valid: bool, skip_worktree: bool }`, one per input path, in input
   order. It does exactly one status run and loads the index exactly once.
   - A path outside this work tree, or inside `.git`, gets `WcStatus::None` and no flags.
   - **Pathspecs.** Each remaining path becomes one literal pathspec (`:(literal)<rel>`), so a
     file named `[draft].txt` matches itself and not `d.txt`. When the work-tree root is among
     the paths, the run has no pathspec (the whole tree).
   - **Emission.** Untracked files use `gix::status::UntrackedFiles::Collapsed`, and ignored
     entries use `EmissionMode::CollapseDirectory`. An untracked or ignored folder comes back as
     one entry, not one entry per file inside it.
   - **Fold.** A path's entries are those whose path equals the path, lies under it, or is a
     collapsed folder that contains it. The path's status is the highest `WcStatus` among them,
     with the rules `path_status_with` has today: `unversioned_as_modified` turns Unversioned into
     Modified for a folder with tracked files (or the root). A folder whose highest status is
     above Normal takes it. An untracked or ignored folder with no tracked files takes that
     status. Every other folder is Normal. A file with no entry is Normal.
   - **Entry matching** compares path components directly. It does not build a new string per
     entry.
   - **Index lookups.** "Has tracked files under `rel`" is a binary search for the `rel/` prefix
     in the sorted index entries, not a scan. `assume_valid` and `skip_worktree` come from the
     same loaded index (`entry_by_path`), for files only.
3. `Repo::path_status` and `Repo::path_status_with` keep their signatures and results. They call
   `path_states` with one path. `Repo::index_flags` stays for its other callers
   (`koopagit-dialogs`, `listops`).

### Part 2: `koopagit-shell status` (overlays)

1. **`overlay::overlays_for_paths(paths: &[PathBuf], s: &OverlaySettings) -> Vec<Option<Overlay>>`**,
   one result per input path, in input order. Per path, the rules of today's `overlay_for_path`
   apply in the same order:
   - a path with a `.git` component gets `None`;
   - a path in no work tree gets `None`;
   - a path the include/exclude filter rejects gets `Normal` when it is a folder and
     `ShowExcludedAsNormal` is on, else `None`;
   - with `CacheType` 0, a folder gets `Normal` and a file gets `None`;
   - every other path joins its repository's single `path_states` run, and `overlay_for` maps
     the result.
   Paths are grouped with `Repo::discover_grouped`. Only paths that reach the last rule join a
   status run, and a repository with no such path runs no status.
2. `overlay_for_path(path, s)` keeps its signature (Explorer uses it). It returns the single
   result of `overlays_for_paths(&[path.to_owned()], s)`.
3. The `status` command calls `overlays_for_paths` once with every path. It prints one line per
   input path, in input order, duplicates included: `<overlay-id>\t<path>`, with `none` when no
   overlay applies. This is today's format.
4. **Paths on stdin.** `koopagit-shell status --stdin` reads the path list from stdin and ignores
   other arguments after the flag.
   - When the input holds a NUL byte, paths are separated by NUL. Otherwise they are separated
     by newlines, and a `\r` before a newline is dropped.
   - Empty entries are skipped.
   - Bytes that are not valid UTF-8 are decoded lossily. Such a path does not exist, so it gets
     `none`, as a missing path does today.
   - Without `--stdin`, `status` never reads stdin, so a caller with an empty list cannot hang.
5. **Help.** `koopagit-shell --help`, `-h` and `help` print the usage to stdout and exit with
   success. Any other unknown command still prints it to stderr and fails. The usage gains the
   line `koopagit-shell status --stdin` and one sentence on the separators: "With --stdin, paths
   are read from standard input, separated by NUL when the input contains one, else by newlines."
   The module doc comment at the top of the binary says the same.

### Part 3: the context menu (`selection::analyse`)

1. **One `Repo` per query side.** The first item is discovered once and the background folder is
   discovered once. When both lie in the same work tree, the background reuses the first item's
   `Repo`, unless the background folder is itself a work-tree root of another repository.
2. **`INVERSIONEDFOLDER` without a new search.** For a file, or for a folder that is not its work
   tree's root, the parent lies in the same work tree, so the flag follows from the `Repo` found.
   Only for a work-tree root is the parent searched, and that one search also answers the
   submodule check below.
3. **Submodule check once.** `is_submodule_root` runs at most once per `Repo` in a query. Its
   result sets both the `SUBMODULE` flag and `Selection::is_submodule`.
4. **Inaccessible.** `inaccessible(dir)` reuses the failed discovery result instead of calling
   `Repo::discover` again.
5. **File status.** A file's status comes from `path_status` (one status run with one literal
   pathspec, as in Part 1). Its flags are set as today.
6. **Folder status without a recursive status.** For the first item when it is a folder, and for
   the background folder, the status comes from the index:
   - a folder that is the work-tree root, or has tracked files under it (binary search, as in
     Part 1), is Conflicted when an index entry under it has a stage above 0, and Normal
     otherwise;
   - a folder with no tracked files under it uses `path_status` limited to that folder. This
     walks only the untracked folder, and keeps today's Unversioned or Ignored result.
   A versioned folder is never Added, Deleted or Modified here (Decision 5).

### Tests

The existing tests in `koopagit-core` (`status.rs`, `repo.rs`) and `koopagit-shell`
(`overlay.rs`, `selection.rs`, `menu.rs`) pass unchanged. New tests:

1. `koopagit-core`, `discover_grouped`: two repositories plus a folder outside any repository.
   Mixed files and folders across both. The result has two groups with the right indices in
   input order, and the outside path in `outside`. A nested repository folder inside the first
   repository forms its own group.
2. `koopagit-core`, `path_states`: one call over a clean file, a modified file, an untracked file,
   an ignored file, a file inside an untracked folder, an untracked folder, a folder with a
   modified file, and the root. Each result equals `path_status_with` called on that path alone,
   with `unversioned_as_modified` off and on. A file with `skip-worktree` set reports it.
3. `koopagit-core`, literal pathspecs: with untracked `[draft].txt` and tracked, clean `d.txt`,
   `path_states` gives Unversioned and Normal.
4. `koopagit-shell` integration test (`crates/koopagit-shell/tests/status_cli.rs`), running the
   built binary with `KOOPAGIT_SETTINGS` pointing to an empty file in a temp folder:
   - `status` with paths across two repositories and one non-repository path prints one line
     per path in input order, with the expected overlay ids, and `none` for the non-repository
     path;
   - `status --stdin` with the same paths, NUL-separated and newline-separated, prints the same
     output;
   - `--help` exits with success and its output mentions `--stdin`.
5. `koopagit-shell`, `selection.rs`: a folder with an added file and a folder with a conflicted
   file. The first gets `NORMAL` and not `ADDED`. The second gets `CONFLICTED`. An untracked
   folder gets no `INGIT`, and an ignored folder gets `IGNORED`.

### Docs

- `docs/divergences.md`, "Status cache" row: add that one query computes the status once per
  repository, and that the context menu takes a folder's status from the index. The "no cache
  process" reason stays.
- `CHANGELOG.md`: one entry under the unreleased section for faster overlays and context menus,
  and one for `koopagit-shell status --stdin`.

## To-dos

None.

## Decisions

### Decision 1: How does a caller pass paths on stdin?

- **An explicit `--stdin` flag.** `status` reads stdin only when asked.
- **Read stdin when no path arguments are given.** No flag, but a caller with an empty list
  whose stdin is a terminal or an open pipe would hang.

**Recommended:** an explicit `--stdin` flag.
**Chosen:** an explicit `--stdin` flag.
**Why:** an empty path list today prints nothing and returns at once. The flag keeps that, and it
matches git's own `--stdin` convention.

### Decision 2: How does `status --stdin` tell the separator?

- **NUL when the input holds one, else newline.** One flag, and both forms the issue names work.
- **Two flags (`--stdin` and `-z`).** Explicit, like git, but one more option to document.

**Recommended:** NUL when the input holds one, else newline.
**Chosen:** NUL when the input holds one, else newline.
**Why:** a path cannot contain NUL, so its presence is unambiguous. A newline-separated list
with no NUL in it reads the same either way.

### Decision 3: How are paths grouped by repository without opening a repository per path?

- **Search once per distinct start folder, open once per repository.** Locate with
  `gix::discover::upwards`, then open each distinct repository once.
- **Call `Repo::discover` per path and merge equal work trees.** Simple, but it opens a
  repository per path, which is the cost the issue removes.

**Recommended:** search once per distinct start folder, open once per repository.
**Chosen:** search once per distinct start folder, open once per repository.
**Why:** a file-manager listing is mostly files of one folder. They share one search and one open.

### Decision 4: How does a folder overlay avoid listing every untracked and ignored file?

- **Collapsed emission.** Untracked and ignored folders come back as one entry. The fold also
  counts a collapsed folder that contains the requested path.
- **Stop early once the worst status is known.** Saves time only when a folder is conflicted or
  modified, and a batched run serves many paths at once, so it can rarely stop.

**Recommended:** collapsed emission.
**Chosen:** collapsed emission.
**Why:** it cuts the cost of large untracked or ignored folders (for example `target/`) for every
query, and gix's collapse still reports entries whose status differs from the folder's, so
today's results stay the same.

### Decision 5: What status does the context menu give a versioned folder?

- **From the index: Conflicted or Normal.** A folder with tracked files is Conflicted when an
  entry under it is unmerged, else Normal. It is never Added or Deleted.
- **Keep the recursive fold.** Today a folder with an added file gets `ADDED` and loses "Show
  log", which TortoiseGit does not do.

**Recommended:** from the index: Conflicted or Normal.
**Chosen:** from the index: Conflicted or Normal.
**Why:** the issue asks for an index-only check, and TortoiseGit never gives a folder the Added
or Deleted status (`GitStatus::GetAllStatus` turns them into Modified). A Modified folder gets no
status flag in the menu, and every menu entry that `NORMAL` excludes is shown for a folder through
`FOLDERINGIT`, so Normal shows the same entries.

### Decision 6: Are pathspecs literal?

- **Literal (`:(literal)`).** Each requested path matches only itself and what lies under it.
- **As today (glob).** A name with `*`, `?` or `[` is read as a pattern and can miss itself.

**Recommended:** literal.
**Chosen:** literal.
**Why:** a batched call passes every name in a folder listing, so a glob character in one name
would give that path a wrong overlay. Literal pathspecs cost nothing.

### Decision 7: Where do grouping and folding live?

- **In `koopagit-core`, with `koopagit-shell` calling them.** Both are git logic with no OS or GUI
  dependency.
- **In `koopagit-shell`.** Closer to the only callers, but it would need `gix` directly.

**Recommended:** in `koopagit-core`.
**Chosen:** in `koopagit-core`.
**Why:** the architecture rules keep git logic in the core library, and `koopagit-shell` today
depends only on `koopagit-core`.
