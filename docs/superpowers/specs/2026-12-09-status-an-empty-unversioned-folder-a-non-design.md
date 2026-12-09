# Status: an empty unversioned folder, a nonexistent path and a failed status must not report Normal

Issue: #69

## Goal

Overlays and the context menu stop treating unknown things as versioned. Today (`main` at
cd7a2e6), four cases still report Normal:

1. **An empty folder with no tracked files.** `Repo::path_states`
   (`crates/koopagit-core/src/status.rs:392-401`) folds no status entries to Normal, because
   gix lists no entry for an empty folder. `Repo::folder_status` hands such a folder to
   `path_status`, so the context menu gets Normal too.
2. **A path that does not exist.** It is not a folder on disk, so it takes the file branch
   (`status.rs:410-411`), and no entry folds to Normal.
3. **A folder whose only content is ignored**, but which no ignore rule matches. It reports
   Ignored. TortoiseGit's default mode reports Unversioned (`docs/spec/spec-shell.md` §2.4).
4. **A failed status in the context menu.** `selection::analyse`
   (`crates/koopagit-shell/src/selection.rs:172` and `:216`) falls back to Normal. The overlay
   already shows nothing on an error (`crates/koopagit-shell/src/overlay.rs:171`).

Upstream's TGitCache, the default "exe" mode that KoopaGit follows (`docs/divergences.md`,
"Status cache" row), does this:

- An empty folder starts with the most important file status at unversioned, so it shows
  unversioned (`CachedDirectory.cpp`, `EnumFiles` and `RefreshMostImportant`).
- After the fold, `CalculateRecursiveStatus` turns ignored into unversioned when the folder's
  own status is not ignored: "hack to show folders which have only ignored files inside but are
  not ignored themself". This also covers a folder with both untracked and ignored files.
- A path that is not versioned and not a folder gets none (`GetStatusForMember`).
- A failed status gets none. Only the "Shell" cache modes fall back to normal on an error
  (`ContextMenu.cpp`, `CShellExt::Initialize`), and KoopaGit treats those modes like the
  default mode.

Out of scope: the `CacheType` 0 ("None") rule, which gives every folder in a work tree the
Normal overlay, and the excluded-path rule (`ShowExcludedAsNormal`). Both are upstream
behaviour and do not change. The Explorer, Finder and Nautilus extensions do not change: they
read the overlay and the menu from the shared code.

## Design

### Part 1: folder and path rules (core, `crates/koopagit-core/src/status.rs`)

`Repo::path_states` decides each requested path's status in this order. "Tracked under" is
today's `has_tracked_under`: the work-tree root, or a folder with an index entry under
`rel/`. The fold (`folded`) and the `UnversionedAsModified` rule are as today.

**A folder on disk** (`is_tree_dir`):

1. When `folded` is above Normal (Deleted, Modified, Added, Conflicted), the folder takes it.
   This is today's rule, and it keeps the file-to-folder swap in
   `path_states_keep_mixed_folders_like_before` as it is.
2. Otherwise, when something is tracked under it, the folder is Normal (as today).
3. Otherwise nothing under it is tracked. The folder is **Ignored** when the repository's ignore
   rules match the folder itself or a folder above it inside the work tree (Decision 3). In
   every other case it is **Unversioned**: an empty folder, a folder of untracked files, a folder
   whose only content is ignored, and a folder with both untracked and ignored files
   (Decision 4).

**A path that does not exist** (`std::fs::symlink_metadata` fails; a broken symlink exists):

- When the index has no entry at `rel` and no entry under `rel/`, the status is
  **`WcStatus::None`** (Decision 2), whatever `folded` holds. The flags are both false.
- Otherwise it is handled as a file today: a missing tracked file is Deleted, a deleted folder
  with tracked files under it is Deleted, and a skip-worktree file that is not on disk stays
  Normal with `skip_worktree` set.

**A file on disk**: as today (`folded`, or Normal when nothing folds).

The ignore check builds gix's exclude stack for the index at most once per `path_states` call,
and only when some requested folder reaches step 3. It checks the folder and each folder above
it, up to but not including the root, as directories. Pathspecs, grouping and the single status
run do not change.

`Repo::folder_status` needs no change of its own. A folder with no tracked files already goes to
`path_status`, which now follows the rules above. Its doc comment and the doc comment of
`path_states` say the new rules.

The test helper `reference_status` in `status.rs` gets the same folder and nonexistent-path
rules, so `assert_matches_reference` keeps comparing the batch with the single-path result.

### Part 2: a failed status in the context menu (`crates/koopagit-shell/src/selection.rs`)

Both `.unwrap_or(WcStatus::Normal)` calls become `.unwrap_or(WcStatus::None)` (Decision 5):

- **The first selected item.** `not_versioned(None)` clears `INGIT`, and no status flag is set,
  so no `NORMAL`. The item gets the menu of an item that is not versioned.
- **The background folder.** No status flag is set, so no `NORMAL`. `INGIT` still comes from the
  admin mask: upstream ORs the folder's mask into the item flags, so a background click inside a
  work tree always has `INGIT` (`spec-shell.md` §3.3). This is the same as for an unversioned
  background folder today.

The overlay code already shows no overlay when `path_states` fails, and does not change.

### Part 3: the menu of an unversioned folder

The menu follows from the status; `selection.rs` and `menu.rs` need no other change. An empty
folder, or a folder whose only content is ignored, now loses `INGIT` and `NORMAL`. So it gains
"Add to ignore list", and keeps "Add...". "Sync..." and "Commit..." stay in its menu, because
upstream's admin mask gives every folder inside a work tree `FOLDERINGIT` (`spec-shell.md` §3.1,
`GetAdminDirMask`), and those entries show for `FOLDERINGIT` (Decision 1). This is how an
untracked folder with files behaves today.

### Tests

Each case has a unit test.

`crates/koopagit-core/src/status.rs`:

- **Empty folders.** An empty folder at the root and one inside a tracked folder are
  Unversioned through `path_status`, `path_status_with(.., true)` and `folder_status`. An empty
  folder that `.gitignore` matches (`e-ign/`) is Ignored. An empty folder inside an ignored folder
  (`target/sub`, with `target/` ignored) is Ignored. A folder that holds only an empty folder is
  Unversioned.
- **Only ignored content.** A folder `o` with `o/x.log` and `o/deep/y.log` (`*.log` ignored) is
  Unversioned, and so is `o/deep`. The file `o/x.log` stays Ignored. `folder_status(o)` is
  Unversioned.
- **Mixed content.** In `path_states_keep_mixed_folders_like_before`, the folder `u` (an untracked
  file and an ignored file) changes from Ignored to Unversioned. `u/x.log` stays Ignored, and `x`
  stays Added.
- **Nonexistent paths.** A missing name at the root, in a tracked folder, inside an untracked
  folder and inside an ignored folder are `WcStatus::None`, with both flags false. A tracked file
  deleted from disk is Deleted. A tracked folder deleted from disk is Deleted. A skip-worktree
  file removed from disk is Normal with `skip_worktree` set.
- **Batch.** `assert_matches_reference` runs over all the paths above, with the updated
  `reference_status`.

`crates/koopagit-shell/src/selection.rs`:

- An empty folder as the item: `INGIT` and `NORMAL` are clear, and `FOLDER` and `FOLDERINGIT` are
  set. The menu built from that selection (`actions::query_menu`) holds "Add to ignore list".
- A nonexistent file as the item: `INGIT` and `NORMAL` are clear.
- A failed status: the test writes bytes that are not an index to `.git/index`. A file item and a
  folder item then have `INGIT` and `NORMAL` clear. A background click on the root has `NORMAL`
  clear.

`crates/koopagit-shell/src/overlay.rs`:

- `overlays_for_paths` gives `Overlay::Unversioned` for an empty folder, no overlay for a
  nonexistent path, and no overlay for every path when `.git/index` is not a valid index.

`crates/koopagit-shell/tests/status_cli.rs`:

- `koopagit-shell status` prints `unversioned` for an empty folder and `none` for a nonexistent
  path.

### Docs

- `docs/divergences.md`, "Status cache" row: add that when the status cannot be read, the menu
  item gets no status, as in upstream's default mode, while upstream's "Shell" modes fall back to
  Normal. The rest of the row stays true.

## To-dos

None.

## Decisions

### Decision 1: Does an empty or unversioned folder keep "Sync..." and "Commit..." in its menu?

- **Keep them, as upstream does.** The admin mask gives every folder in a work tree
  `FOLDERINGIT`, and those entries show for it. The status change adds "Add to ignore list".
- **Remove them.** Clear `FOLDERINGIT` for a folder that is not versioned, as the issue's first
  goal suggests. "Sync...", "Commit..." and every other entry that needs `FOLDERINGIT` would go.

**Recommended:** keep them, as upstream does.
**Chosen:** keep them, as upstream does.
**Why:** TortoiseGit is the spec, and the issue itself asks for "as upstream does".
`GetAdminDirMask` sets `FOLDERINGIT` for every folder in a work tree (`spec-shell.md` §3.1), so
TortoiseGit shows Sync and Commit for an untracked folder. The wrong part was the Normal status,
and that is fixed.

### Decision 2: What status does a path that does not exist get?

- **None.** No overlay, and the menu of an item that is not versioned.
- **Unversioned.** The Unversioned overlay on a name that is not on disk.

**Recommended:** None.
**Chosen:** None.
**Why:** TGitCache gives none to a path that is neither versioned nor a folder
(`GetStatusForMember`), and there is nothing on disk to draw an overlay on. A missing tracked
file keeps Deleted, because the index knows it.

### Decision 3: How does KoopaGit tell an ignored folder from a folder of ignored files?

- **The ignore rules.** Ask gix's exclude stack whether the folder, or a folder above it,
  matches.
- **The status walk.** Read it from the collapsed entries gix returns.

**Recommended:** the ignore rules.
**Chosen:** the ignore rules.
**Why:** upstream keys the rule on the folder's own status, which is what the ignore rules say.
The collapsed walk does not always say which of the two it saw, and an empty folder has no entry
at all. The check runs only for folders with nothing tracked under them.

### Decision 4: What does a folder with both untracked and ignored files report?

- **Unversioned.** The same rule as a folder of only ignored files.
- **Ignored, as today.** Only a folder of only ignored files changes.

**Recommended:** Unversioned.
**Chosen:** Unversioned.
**Why:** upstream applies its rule to the result of the fold. Ignored ranks above unversioned, so
a mixed folder folds to ignored and then becomes unversioned. Keeping Ignored would leave a
known difference from upstream in the same code path.

### Decision 5: What does the context menu do when the status query fails?

- **Treat the item as having no status.** No `NORMAL`, and `INGIT` is cleared for the selected
  item, so it gets the menu of an item that is not versioned.
- **Show no menu.** Return no entries at all.

**Recommended:** treat the item as having no status.
**Chosen:** treat the item as having no status.
**Why:** TortoiseGit's default mode leaves the status at none when the cache cannot answer, and
still builds the menu. A person still gets a menu with Settings and Help, which helps them
repair a broken repository. Upstream's normal fallback belongs to the "Shell" modes,
which KoopaGit treats like the default mode.
