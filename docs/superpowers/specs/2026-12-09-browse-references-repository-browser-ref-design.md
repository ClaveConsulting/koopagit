# Browse References / Repository Browser / RefLog: remove quadratic tree building and blocking git calls

Issue: #34

## Goal

Browse References, the Repository Browser, the RefLog and the "Delete remote tags" dialog stay
responsive in a repository with tens of thousands of refs and an 80,000-file tree. The lists show
the same entries in the same order as today, with one exception: Decision 2 fixes a case where
the Browse References tree showed a folder under the wrong parent.

Today these dialogs do work that grows with the square of the input, or wait on git on the UI
thread:

| Where | What happens today |
| --- | --- |
| `refbrowse.rs`, `tree_nodes` | For every folder, `has_children` scans every folder with a `format!` per comparison. |
| `repobrowser.rs`, `State::enter` and `visible_nodes` | Each child of the shown folder is mapped back with `position()` over all entries. `visible_nodes` calls `children()`, a full scan plus a sort that lowercases inside the comparator, once per visible folder and again for each of its children. |
| `extras.rs`, `Repo::tree_entries` | The browser loads the whole tree with `git ls-tree -r -t -l`, so git reads every blob's size before anything is shown. |
| `refbrowse.rs`, `delete_remote_tags` | `git ls-remote --tags <remote>` runs on the UI thread when the dialog opens and on F5. A slow or unreachable remote freezes the window. |
| `repobrowser.rs`, Revert | One `git checkout` per selected item. |
| `repobrowser.rs`, Save as | The whole blob is held in memory before it is written. |
| `reflog.rs`, Revert and the merge submenus | One `git rev-list --parents` per selected row, and one `git show` per parent, on the UI thread. |
| `reflog.rs`, "Ref:" box | A Slint `ComboBox` creates one element per item when it opens: HEAD, the stash and every local branch. The Repository Browser's "Revision:" box (`EditCombo`) does the same with every branch and tag. |

## Behaviour after the change

### Browse References (`crates/koopagit-dialogs/src/refbrowse.rs`)

- `tree_nodes` builds the folder tree in `O(n log n)` for `n` folders:
  1. Collect the folders into the `BTreeSet`, as today.
  2. Build a `HashSet` of parents once: for each folder `p` other than `refs`, insert the part of
     `p` before its last `/`.
  3. Sort the folders by rank (refs, heads, remotes, tags, others, as today), then by their
     path components (`a.split('/').cmp(b.split('/'))`). Decision 2 explains why the components
     are compared.
  4. A folder's `has_children` is "the parent set holds its path". No `format!` and no scan.
- `visible_nodes`, `under`, `initial_selection` and the list filter stay as they are. Their cost
  is linear in the number of refs per click.
- "Delete remote tags" (`delete_remote_tags`) lists the tags on a background thread:
  - It uses `crate::worker::LatestWorker`, the helper the Log and the viewers use. Opening the
    dialog submits one request, and F5 submits another. A newer request makes the older result
    stale, so a slow first answer never replaces a newer one.
  - When a request is submitted, the dialog clears the list and sets the status text to
    `Loading...`. The worker runs `git ls-remote --tags -- <remote>` exactly as today. When it
    returns, the UI thread fills the list and sets the status text as today: `<n> tag(s)`, or
    git's error text.
  - The window stays responsive while the request runs. Cancel closes it. OK with nothing checked
    does nothing, as today, so OK during loading does nothing.
- The `is_ancestor` check before the delete question stays on the UI thread (see Out of scope).

### Repository Browser (`crates/koopagit-dialogs/src/repobrowser.rs`, `crates/koopagit-core/src/extras.rs`)

The browser lists the tree one folder at a time, when the folder is first shown or expanded,
the way TortoiseGit's `CRepositoryBrowser` reads a tree node when it is first opened.

**Core (`koopagit-core`), read with `gix`:**

- `Repo::tree_id(rev: &str) -> Result<String>` resolves `rev` and peels it to its root tree id.
- `Repo::tree_level(tree: &str, dir: &str) -> Result<Vec<TreeEntry>>` lists the direct children
  of `dir` (`""` is the root) in the tree `tree`:
  - Each entry has the same `path`, `name`, `kind`, `oid`, `executable` and `symlink` values
    that `parse_ls_tree` gives today.
  - `size` is set for blobs from the object header (`find_header`), so no blob is
    decompressed. It is `None` for folders and submodules, as today.
  - A new field, `TreeEntry::has_subfolders: bool`, is true for a folder whose own tree holds at
    least one folder. It is false for every other entry. `tree_level` reads each child folder's
    tree object to set it.
  - The entries are sorted as `children()` sorts them today: folders first, then by lowercase
    name. The key is computed once per entry (`sort_by_cached_key`, which is stable, so names
    that differ only in case keep git's order).
  - When `dir` is not a folder in the tree, it returns an error.
- `Repo::tree_entries`, `parse_ls_tree` and `children` are removed. Only the Repository Browser
  and their own tests use them.

**Dialog state:**

- `State` holds the root tree id of the shown revision (`tree`) and a
  `levels: HashMap<String, Vec<TreeEntry>>` cache of the folders listed so far. The
  `entries: Vec<TreeEntry>` and `items: Vec<usize>` fields go away. The list shows
  `levels[dir]`, and a selected row indexes into it directly.
- Loading a revision (opening the dialog, the "Revision:" box, "Show"): resolve `tree_id(rev)`,
  clear `levels`, set `expanded` to the root only, and enter the root. When `rev` is invalid,
  the notice shows `"<rev>" is invalid.` and the error, as today.
- Entering a folder lists the folder and each of its ancestors that is not yet in `levels`,
  expands the ancestors as today, and resets the selection. No `position()` lookup remains.
- Expanding a folder in the tree lists it when it is not yet in `levels`.
- `visible_nodes(levels, expanded)` walks from the root through expanded folders only. A node's
  `has_children` is its entry's `has_subfolders`. The root's `has_children` is "the root level
  holds a folder". The cost is the number of visible rows.
- The tree menu finds the clicked folder's entry in its parent's level, not by a scan of all
  entries. The root keeps its synthetic `/` entry.
- F5 resolves the revision again, clears `levels`, sets `expanded` to the root only, and enters
  the folder that was shown when it still exists in the new tree. Otherwise it shows the root.
  This is today's behaviour.
- The listing stays on the UI thread. One level is one tree read plus one header read per blob,
  which takes milliseconds even for a folder with thousands of files.

**Revert ("Revert to this revision" on several items):**

- One git call reverts all selected items:
  `git checkout --pathspec-from-file=- --pathspec-file-nul --end-of-options <rev> --`, with the
  items' paths written to git's standard input, each ended by a NUL byte. Standard input avoids
  the Windows command-line length limit when many files are selected. Git 2.25 and later accept
  these options for `checkout`, and the oldest git KoopaGit supports on Linux is 2.34.
- `koopagit-core` gets `Git::output_with_input(args, input: &[u8]) -> Result<GitOutput>`. It runs
  like `Git::output`, with standard input piped. It writes `input` from a separate thread, so a
  git process that fills its output pipe first cannot block it.
- On success the notice says `<n> files reverted to <rev>.`, where `<n>` is the number of
  selected items, as today. On failure it shows git's error text, as today. When a path does not
  exist in `<rev>`, git reports it before it writes any file, so nothing is reverted.

**Save as:**

- `koopagit-core` gets `Repo::save_blob(rev: &str, path: &str, dest: &Path) -> Result<()>`. It
  runs the same `git show <rev>:<path>` with standard output sent straight to a temporary file
  in `dest`'s folder, named `.<file name>.koopagit-<process id>.tmp`. On success it renames the
  file over `dest`. On failure, or when git cannot start, it deletes the temporary file and
  `dest` is not touched.
- The dialog's error text is unchanged: `Failed to checkout file "<path>" of revision <rev> to
  "<dest>".` followed by git's error text.

### RefLog (`crates/koopagit-dialogs/src/reflog.rs`)

- `koopagit-core` gets `Repo::parent_summaries(rev: &str) -> Result<Vec<(String, String)>>`. It
  reads the commit with `gix` and returns each parent's full id and subject line, in parent
  order.
- Revert by this commit: the dialog opens the repository once. For each pending id, the commit
  is a merge when `parent_summaries` returns more than one parent. An error counts as "not a
  merge", as today. No git process runs before the progress window.
- `parent_labels`, which builds the "Parent 1: ..." submenu entries when the menu opens on one
  row, uses `parent_summaries` in place of `rev-list` and one `git show` per parent. The label
  text (`parent_label`) is unchanged.
- The "Ref:" box keeps its items (HEAD, the stash when there is one, every local branch, and the
  `/ref:` value when it is not among them). It uses the new `ListCombo` widget (below), so
  opening it creates only the rows that fit on screen.

### Drop-down widgets (`crates/koopagit-ui/ui/remote_widgets.slint`)

- A new widget, `ListCombo`, replaces Slint's `ComboBox` in the RefLog's "Ref:" box. It is a
  drop-down list: the user picks an item but cannot type.
  - It looks like `EditCombo` without the text field: the current item's text in a framed box,
    and the `▾` button.
  - Its popup holds a `ListView`, which creates rows only for the visible part. The popup is as
    wide as the box and shows at most 12 rows of 22 px. When it opens, it scrolls so the current
    item is visible.
  - Its properties match `ComboBox`'s, so the dialog code does not change: `model: [string]`,
    `current-index` (in-out), `current-value` (out) and the `selected(string)` callback.
  - Its keys and mouse actions are those of the Slint `ComboBox` it replaces. With the popup
    closed: Up and Down move the selection and fire `selected`, Return and a click open the
    popup, and the mouse wheel moves the selection while the box has the focus. In the popup: Up
    and Down move the selection and fire `selected`, a click picks an item and closes the popup,
    and Return or Escape closes it. Alt+R still moves the focus to it.
- `EditCombo`'s popup uses the same `ListView` with at most 12 rows and scrolls to keep the
  highlighted row visible. This fixes the Repository Browser's "Revision:" box, which lists every
  branch, remote branch and tag. Its keys and behaviour do not change, and its other uses (Push,
  Pull, Fetch, Sync, Clone) have short lists and look the same.

### Tests

The issue asks for tests of the tree builders with nested folders. The build adds:

- `refbrowse.rs`:
  - `tree_nodes` with nested folders: `refs/heads/feature/sub/a`, `refs/heads/feature-x/b`,
    `refs/heads/main`, `refs/remotes/origin/team/x`, `refs/tags/v1`. The test checks the full
    order (`feature`, then `feature/sub`, then `feature-x`), each `depth` and each
    `has_children`.
  - 20,000 generated refs in nested folders. For every node, `has_children` must equal "some
    other node's path starts with `<path>/`" (today's definition, computed in the test), and
    every node must come after its parent.
  - The existing `tree_folders_and_visibility` test still passes unchanged.
- `repobrowser.rs`: `visible_nodes` over `levels` with three nested levels (`src`, `src/lib`,
  `src/lib/deep`). It checks the rows with nothing expanded, with `src` expanded, and with `src`
  and `src/lib` expanded, including each `depth` and `has_children`. The existing `info_text`
  checks stay.
- `koopagit-core`, against a temporary repository:
  - `tree_level` at the root and at `src` and `src/lib`. The test checks the order (folders first,
    then by lowercase name), the sizes, `has_subfolders`, the executable flag, and a submodule
    entry added with `git update-index --add --cacheinfo 160000,<id>,vendor`. It also checks
    that an unknown `dir` is an error. It replaces the `tree_listing` test.
  - `save_blob` writes the file's content. A failing call (an unknown path) leaves an existing
    `dest` unchanged and leaves no temporary file.
  - The one-call revert: change three committed files, revert two with the command above through
    `Git::output_with_input`, and check that only those two are restored.
  - `parent_summaries` returns one parent for a normal commit and two, in order and with their
    subjects, for a merge.
- `crates/koopagit-dialogs/tests/keyboard_log.rs`: the RefLog dialog with 10,000 items in
  `refs`. Down with the box focused moves `ref-index` and fires `ref-changed`. Return opens the
  popup, Down then Return picks the next item. The existing `reflog_keys` and the `EditCombo`
  tests in `keyboard_remote.rs` still pass.

The "Delete remote tags" worker needs an event loop and a remote, so no test drives it. The
existing `parse_remote_tags` test and the `LatestWorker` tests cover its parts.

### Documentation

`docs/divergences.md`, section "Log, RefLog, Browse References, Reset", gets two rows:

| Area | TortoiseGit | KoopaGit | Reason |
| --- | --- | --- | --- |
| Delete remote tags | Lists the remote's tags with `ls-remote` before the dialog can be used. | Lists them on a background thread. The status line shows "Loading..." until they arrive, and F5 lists them again the same way. | A slow or unreachable remote would freeze the window, which Slint cannot repaint while it waits. |
| Repository Browser revert | One `git checkout <rev> -- <path>` per selected item. | One `git checkout` for all selected items, with the paths on standard input. When a path does not exist in the revision, no item is reverted. | One process instead of hundreds, and no command-line length limit on Windows. |

## Out of scope

- The `is_ancestor` check that decides whether the delete question warns about an unmerged
  branch. It runs once per user action, only for a single selected ref, and the question cannot
  be shown before it knows the answer. TortoiseGit runs the same check before its message box.
- The Log dialog's own merge-parent menus. The issue names only the RefLog.
- `Repo::extract_blob`, used by Open, Compare and Diff, which already writes to a temporary file.

## To-dos

None.

## Decisions

### Decision 1: How does Browse References find out whether a folder has children?

- **A parent set built once per load.** For each folder, insert its parent. A folder has
  children when the set holds it.
- **Sort and check the next entry.** A folder has children when the next folder in sorted order
  starts with `<path>/`.

**Recommended:** a parent set built once per load.
**Chosen:** a parent set built once per load.
**Why:** it is correct for any sort order. With plain string order the next entry can be a
sibling: `feature-x` sorts between `feature` and `feature/sub`, because `-` comes before `/`.

### Decision 2: In what order does the ref tree list its folders?

- **By path components.** `feature` is followed by its own subfolders, then by `feature-x`.
- **By the whole path as a string, as today.**

**Recommended:** by path components.
**Chosen:** by path components.
**Why:** with string order, `feature/sub` is listed after `feature-x` and drawn as its child. The
tree is then wrong for any folder name with a character that sorts before `/`, such as `-` or
`.`. TortoiseGit sorts each level of its tree, so components match it. Every other order is
unchanged.

### Decision 3: How does the Repository Browser read the tree?

- **One folder at a time, with `gix`, when the folder is first shown or expanded.**
- **The whole tree once, as today, with index maps that remove the quadratic steps.**

**Recommended:** one folder at a time.
**Chosen:** one folder at a time.
**Why:** an 80,000-file tree no longer costs a full `ls-tree -r -l` with every blob's size before
the first folder shows. TortoiseGit also reads a tree node when it is first opened. `CLAUDE.md`
puts fast read-only queries on `gix`.

### Decision 4: What does the browser list when the revision moves while it is open?

- **The tree resolved when the revision was loaded.** Later levels come from the same tree id
  until F5 or a new revision.
- **The revision resolved again for each new level.**

**Recommended:** the tree resolved when it was loaded.
**Chosen:** the tree resolved when it was loaded.
**Why:** today the whole tree is one snapshot. Resolving `HEAD` for each level could mix two
commits in one view after a commit from another window.

### Decision 5: How does a folder in the Repository Browser tree know whether to show an expander?

- **Read each child folder's tree when its parent is listed.** The expander shows only for a
  folder with subfolders, as today.
- **Show an expander on every folder,** and remove it when the folder turns out to have none.

**Recommended:** read each child folder's tree.
**Chosen:** read each child folder's tree.
**Why:** it keeps today's tree exactly. A tree read with `gix` is small and in-process, so even a
folder with a thousand subfolders lists quickly.

### Decision 6: How does "Delete remote tags" run `ls-remote` off the UI thread?

- **The existing `LatestWorker`.** F5 makes an older result stale.
- **A new thread per request.** Results arrive in any order.

**Recommended:** the existing `LatestWorker`.
**Chosen:** the existing `LatestWorker`.
**Why:** it already solves "the newest request wins" for the Log and the viewers. With a thread
per request, a slow first answer could overwrite the result of F5.

### Decision 7: How does one `git checkout` receive many paths?

- **On standard input, with `--pathspec-from-file=- --pathspec-file-nul`.**
- **As arguments after `--`.**

**Recommended:** on standard input.
**Chosen:** on standard input.
**Why:** a folder with thousands of selected files would pass the Windows limit of 32,767
characters on the command line. NUL-ended paths also survive any file name.

### Decision 8: How does Save as avoid holding the blob in memory?

- **Stream git's output into a temporary file beside the destination, then rename it.**
- **Stream straight into the destination.**

**Recommended:** a temporary file, then a rename.
**Chosen:** a temporary file, then a rename.
**Why:** today a failed `git show` leaves the destination untouched. Writing straight into it
would truncate an existing file before git fails. The rename keeps today's behaviour.

### Decision 9: How does the RefLog learn a commit's parents?

- **In-process with `gix`, through `Repo::parent_summaries`.**
- **One batched `git rev-list --no-walk=unsorted --parents <ids>` call.**

**Recommended:** in-process with `gix`.
**Chosen:** in-process with `gix`.
**Why:** it starts no process at all and also replaces the per-parent `git show` calls in the
merge submenus. It is a read-only query, which `CLAUDE.md` puts on `gix`.

### Decision 10: How does the "Ref:" box avoid creating one element per branch?

- **A new `ListCombo` widget whose popup is a `ListView`,** and the same `ListView` in
  `EditCombo`'s popup.
- **Make the "Ref:" box an `EditCombo`,** so the user can type a ref.
- **Show only the first few hundred branches.**

**Recommended:** a new `ListCombo` widget, and the same popup in `EditCombo`.
**Chosen:** a new `ListCombo` widget, and the same popup in `EditCombo`.
**Why:** a `ListView` creates rows only for what is on screen, and every item stays reachable.
`ListCombo` keeps the box a pick-only drop-down, as today. Typing a ref would add a feature
TortoiseGit does not have, and a cut list would hide branches. `EditCombo` has the same cost in
the Repository Browser's "Revision:" box, so it gets the same popup.

### Decision 11: Where does the "Loading..." text show in "Delete remote tags"?

- **In the existing status line under the list,** which later shows `<n> tag(s)` or the error.
- **As a placeholder row in the list.**

**Recommended:** in the status line.
**Chosen:** in the status line.
**Why:** the status line already reports the result of `ls-remote`, so the loading state sits
where its result will appear. A placeholder row would be a check box the user could tick.
