# Submodules in file lists: Submodule Diff dialog, "Show log of submodule", Revert's submodule handling; Three way diff and one unified diff for several files

Issue: #83

## Goal

The file status list's actions (spec-menus §1.4, §1.6) and `/command:diff` and `/command:revert` (spec-dialogs §2.3, §2.5) behave as in TortoiseGit:

1. Compare on a submodule row, and `/command:diff /submodule`, open a new **Submodule Diff** window. It shows the "From" and "To" commits of the submodule with their subjects, the type of change, and TortoiseGit's buttons. Today the diff tries to extract a blob and fails.
2. "Show log of submodule" opens the submodule's own log at the commit the shown revision records.
3. Revert handles submodules. A renamed submodule is moved back with `git mv`. A rename whose old name is now a folder fails with TortoiseGit's message. A "Handle submodules" button follows a revert that touched a submodule. The Revert dialog shows the "unversioned items" note.
4. On a merge commit, rows of files that changed against every parent show "Three way diff" instead of "Compare with base". Each row records its parent number.
5. "Show changes as unified diff" on several selected rows opens one window with one diff, not one window per file.
6. "Show log" and "Show log before rename/copy" pass `/range:` with the range the Log shows.
7. A diff of a file that is missing from the working tree asks TortoiseGit's question instead of only showing an error. A deleted or added row diffs against an empty file.
8. "LFS Lock" and "LFS Unlock" follow the real lock state.

The issue's line numbers are from commit 62a9153. Since then, #42 added the `NumDiffWarning` confirmation. It is in `FileListMenu::check_multiple_diffs` and stays as it is. The rest of the evidence still holds: `filelist_menu.rs` always says "Compare with base", `RowInfo` has no parent number, `row_info` sets `lfs_locked: None`, `GnuDiff1` spawns one `diff /unified` per file, `LogSubmodule` passes no revision, `diffcmd::diff` sends a submodule to blob extraction, and `fileops::revert` has no submodule case.

Upstream sources read for this spec (TortoiseGit master): `GitStatusListCtrl.cpp`, `TGitPath.h`, `GitRevLoglist.cpp`, `Git.cpp`, `GitDiff.cpp`, `SubmoduleDiffDlg.cpp/.h`, `RevertProgressCommand.cpp`, `RevertDlg.cpp`, and parts of `TortoiseProcENG.rc`.

## Design

The work comes in three phases. Each phase leaves the workspace green and can be reviewed on its own.

- **Phase 1**: the file list's menu and actions (items 4 to 8, and the file list half of item 2).
- **Phase 2**: the Submodule Diff window and its routing (item 1).
- **Phase 3**: Revert (item 3).

### Phase 1. File list menu and actions

#### 1.1 Parent number per row

`filelist_menu.rs` gets upstream's two constants from `TGitPath.h`:

```rust
pub const PARENT_MASK: u32 = 0x00FF_FFFF; // 0-based parent index
pub const MERGE_MASK: u32 = 0x0100_0000;  // a merge-combined row
```

- `RowInfo` gets `parent_no: u32`.
- `filelist::Item` gets `parent_no: u32`. Every place that builds an `Item` sets `0`, except the Log (below).
- `FileListMenu::row_info` copies `item.parent_no` into `RowInfo`.

**Who sets it.** The Log lists a commit's files against its first parent (`Repo::commit_changes`, `diff-tree -m --first-parent`). That does not change. When the Log shows a single merge commit (two or more parents), it also asks git which files changed against every parent:

```
git diff-tree -r -c --name-only -z --no-commit-id --end-of-options <commit>
```

A new `Repo::merge_combined_paths(commit) -> Result<HashSet<String>>` in `history.rs` runs it. The Log's file loader (the worker that calls `commit_changes`) calls it for merge commits only, and sets `parent_no = MERGE_MASK` on the rows whose path is in the set. All other rows keep `0`. If the call fails, every row keeps `0` and the Log shows the list as today.

Upstream's Log lists a merge's files once per parent, in "Diff with parent N" groups. KoopaGit's file list has no groups, and listing a path twice without a header would confuse. So the build records this in `docs/divergences.md` (see 1.9).

#### 1.2 "Three way diff"

In `filelist_menu::build`, entry #9 is labelled `Three way diff` when `focused.parent_no & MERGE_MASK != 0`, and `Compare with base` otherwise. The id stays `FileAction::Compare`. Its conditions do not change.

"Compare parent with working tree" and "Revert to parent revision" use the focused row's parent: `<rev>^<(parent_no & PARENT_MASK) + 1>`. `ListInfo::parent_title` is computed for that parent. Today every row has parent index 0, so the result is `<rev>^1`, the same commit as today's `<rev>^`.

#### 1.3 What Compare runs, row by row

Compare keeps the `NumDiffWarning` confirmation, then handles each selected row in order. A new pure function in `filelist_actions.rs` decides what each row does:

```rust
enum CompareStep {
    /// Spawn the launcher (`/command:diff …`).
    Launch(Invocation),
    /// One side is an empty file: `rev:path` on the left (deleted) or right (added).
    Null { rev: String, path: String, side: NullSide },
    /// A merge-combined row: open the merge tool on four versions.
    ThreeWay { commit: String, path: String },
}
fn compare_step(row: &RowInfo, env: &CompareEnv) -> CompareStep
```

`CompareEnv` holds `current_version`, `amend`, whether the repository has commits, and whether `<cv>~1` resolves. The dispatcher resolves that before it calls the function. The function itself runs no git.

The rules follow upstream `StartDiff`. `base` is `HEAD`, or `HEAD~1` when amending.

| Row | Working tree list | Commit list (`cv`) |
| --- | --- | --- |
| A submodule (`is_dir`) | `Launch(diff /submodule /path:<p>)`, plus `/startrev:HEAD~1` when amending | `Launch(diff /submodule /path:<p> /startrev:<cv>^<n+1> /endrev:<cv>)` |
| A merge-combined row | (does not happen) | `ThreeWay` |
| No commits in the repository | `Launch(diff /path:<p>)` (today's empty-left diff) | (does not happen) |
| Deleted or missing (`DEL`) | `Null { rev: base, side: Right }` | `Null { rev: <cv>^<n+1>, side: Right }`, where `n` is the parent index |
| Added (`ADD`) | `Launch(diff /path:<p>)` as today. It keeps rename-source detection. | `Null { rev: cv, side: Left }` |
| `<cv>~1` does not resolve (root commit) | (does not happen) | `Null { rev: cv, side: Left }` |
| Any other row | `Launch(diff /path:<p>)`, plus `/startrev:HEAD~1` when amending (as today) | `Launch(diff /path:<p> /startrev:<cv>^<n+1> /endrev:<cv>)` |

The commit list uses `<cv>^<n+1>` instead of today's `<cv>~1`. With `n = 0` that is the same commit.

The dispatcher runs `Null` and `ThreeWay` itself. It does not start a new process:

- **`Null`.** It extracts `rev:path` with `Repo::extract_blob` and makes an empty temp file with `tempfiles::new_file`. Then it calls `diffcmd::start_diff`. The titles are `rev_title(repo, path, rev)` for the real side, and `<path>: (empty)` for the empty side (today's `diff_with_head` text).
- **`ThreeWay`.** It extracts four files from upstream's revisions. A path that does not exist at a revision gives an empty file.
  - merged: `<commit>:<path>`
  - mine: `<commit>^1:<path>`
  - theirs: `<commit>^2:<path>`
  - base: `<merge-base>:<path>`, where `<merge-base>` is the output of `git merge-base --end-of-options <commit>^1 <commit>^2`. When there is no merge base, base is an empty file.

  It opens the merge tool with names `BASE`, `REMOTE` and `LOCAL`, as upstream `CAppUtils::StartExtMerge(…, L"BASE", L"REMOTE", L"LOCAL")` does. The merged pane's name is `<path>: <short hash of commit>`. A new `diffcmd::start_merge(settings, base, theirs, mine, merged, names, alternative)` holds the code that `conflicteditor` has today: the internal `koopagit-merge /base /theirs /mine /merged …` command or the configured external merge tool. `conflicteditor` calls it with its own names and with `/saverequired /deletebasetheirsmineonclose`. The three-way diff passes neither switch, because it saves nothing.

Shift held when the entry is chosen adds `/alternative` to the launch, and selects the alternative tool for `Null` and `ThreeWay`, as it does for diffs today.

#### 1.4 One unified diff for several rows

"Show changes as unified diff" (`GnuDiff1`) builds one text and opens one window. It does not ask for confirmation, as today. The build runs on `worker::background`. For each selected row, in list order, it appends the output of one git command:

| Row | Command |
| --- | --- |
| Working tree list | `git diff <base> -- <path>` (`base` is `HEAD` or `HEAD~1`) |
| Commit list, parent row (`MERGE_MASK` clear) | `git diff <cv>^<n+1> <cv> -- <path>`. When the row is added and `<cv>~1` does not resolve, `git diff-tree -p --root --no-commit-id -r <cv> -- <path>` |
| Commit list, merge-combined row | `git diff-tree -p -m --no-commit-id -r <cv> -- <path>` |

Each command gets `--no-color` and `--end-of-options` before revisions. Git reads `diff.context` itself. When a command fails, the loop stops. The window opens with what was collected, and a message box shows git's error, as upstream does.

The text goes to a temp file, opened as `koopagit-merge /diff:<file> /title:<title>`, in its own process (the way `logactions::show_patch_text` does it today). The title is `HEAD` (or `HEAD~1` when amending) in a working tree list, and the commit id in a commit list, as upstream's `StartUnifiedDiffViewer` call passes. `koopagit-merge` learns `/title:` for `/diff:` and `/patchfile:`. Without it, the title stays the patch file's path, as today.

"Show changes as unified diff" in the Sync dialog's lists (`GnuDiff2Revisions`) is not part of this item and keeps working as today.

#### 1.5 Log entries and `/range:`

`FileListEnv` gets `displayed_range: Option<String>`, and `FileListMenu` gets `set_displayed_range`. Only the Log sets it. It sets the range it loads the history with (`LogOptions::range`), and `None` when it loads without a range. This is upstream's `m_sDisplayedBranch`.

A pure function `log_invocation(action, row, env, submodule_rev) -> Invocation` builds each entry's command line. It follows `GitStatusListCtrl.cpp`:

- **Show log**: `/command:log /path:<full>`, then `/submodule` when the row is a folder. Then `/range:<displayed_range>` when there is one. Otherwise `/endrev:<cv> /rev:<cv>` when there is a current version.
- **Show log before rename/copy**: `/command:log /path:<full old path>`, then `/submodule` when the row is a folder, then `/range:<displayed_range>` when there is one. No revisions are passed.
- **Show log of submodule**: `/command:log /path:<full>`, with no `/submodule` and no `/range`. Without `/submodule`, the launcher opens the submodule's own repository. The revisions are added under these conditions:
  - there is a current version,
  - the row is not deleted,
  - the setting `LogSubmoduleShowRevision` is on (DWORD, default 1).

  Then the dispatcher reads the recorded commit with `git rev-parse --verify --end-of-options <cv>:<path>` and adds `/endrev:<hash> /rev:<hash>`. When git fails, a message box shows git's error, and the log still opens without revisions, as upstream does.

The Compare Revisions window's "Show log of submodule" (`filediff.rs`, spec-menus §1.7) uses the same lookup with its `rev2`. When `rev2` is the working tree, it passes no revision.

#### 1.6 A missing file in `/command:diff`

In `diffcmd::diff`, when the working tree side of the diff is a file that does not exist, KoopaGit asks:

> The file "<full path>" does not exist in your working tree.
> Do you want to select another file to diff?

The buttons are Yes and No. This happens in both places where the working tree is a side: `diff_with_head` (no revisions), and the case with only `/startrev`.

- **No** ends the command. Nothing else is shown.
- **Yes** opens `pick::open_file` with the title "Select file" and all files. When the picker is cancelled, the command ends. Otherwise the chosen file becomes the working tree side, and its title is the chosen file's full path. The other side stays as it would have been.

This is `IDS_PROC_DIFFERROR_FILENOTINWORKINGTREE` and `CCommonAppUtils::FileOpenSave` in upstream `CGitDiff::Diff`.

#### 1.7 LFS lock state

- `koopagit-core` gets `Repo::lfs_locked_paths() -> Result<HashSet<String>>`. It runs `git lfs locks --json`, like upstream's `FillLFSLocks`. It parses the JSON array and keeps the `path` of each entry with a non-empty `id`. A pure function `parse_lfs_locks(&str) -> Result<HashSet<String>>` does the parsing. Empty output is an empty set. The JSON is read with `serde_json::Value`. `serde_json` is already in `Cargo.lock` (1.0.154), so `koopagit-core` adds it at that version.
- `FileListMenu` keeps `lfs_locks: RefCell<Option<HashSet<String>>>`. In `after_rebuild`, it starts a background load when all of these hold:
  - the list shows the working tree,
  - the mask allows LFS Lock or LFS Unlock,
  - the repository uses LFS (`RepoState::uses_lfs`).

  The load stores the set and clears the menu cache. A refresh starts a new load, so the state is right after "LFS Lock" or "LFS Unlock" runs, because those refresh the list.
- `row_info` sets `lfs_locked: Some(set.contains(path))` once the set is loaded. Before that, and when `git lfs locks` fails (no LFS server, no network), it stays `None`. The builder then shows both entries, as upstream does when its lock column is hidden. No message is shown for a failed load.
- The builder's rule does not change. Lock shows when every selected row is unlocked. Unlock shows when every selected row is locked. A mixed selection shows neither. The rule now gets real data.

#### 1.8 Tests (Phase 1)

In `filelist_menu.rs`, in the style of the existing tests:
- A row with `parent_no = MERGE_MASK` shows `Three way diff` where `Compare with base` was, with the same id and position.
- LFS: a mixed locked/unlocked selection shows neither entry. All unlocked shows only Lock. All locked shows only Unlock. `None` shows both.

In `filelist_actions.rs`:
- `compare_step` for each row of the table in 1.3, and for a row with parent index 1, which diffs `<cv>^2` against `<cv>`.
- `log_invocation`:
  - Show log with and without a displayed range, and on a folder.
  - Show log before rename/copy with a range.
  - Show log of submodule with a hash, with the setting off, and on a deleted row.

In `koopagit-core`:
- `parse_lfs_locks` on empty output, on two locks, and on an entry with an empty `id`.
- A live test of `merge_combined_paths`: a merge in which one file changed on both sides and another changed on one side gives only the first file.

In `diffcmd.rs`: the missing-file branch is decided by a pure function that the test calls (working tree side exists or not). The dialogs themselves are not tested.

#### 1.9 `docs/divergences.md`

The build adds two rows:
- **Merge commit file list.** Upstream lists a merge's files once per parent, in "Diff with parent N" groups. KoopaGit lists them against the first parent, and marks the files that changed against every parent (`git diff-tree -c`) as merge rows. Those rows offer "Three way diff". The reason: KoopaGit's file list has no group headers.
- **LFS lock column.** Upstream shows an "LFS Lock Owner" column. KoopaGit has no such column, but its menu follows the lock state as if the column were shown. When the lock list cannot be read, both entries show, as upstream does with the column hidden.

### Phase 2. Submodule Diff window

#### 2.1 Routing

In `diffcmd::diff`, without `/path2`:
- A folder **without** `/submodule` still opens Check for modifications (spec-dialogs §2.3).
- **With** `/submodule`, the path is diffed as a submodule, whether or not the folder exists (a deleted submodule has no folder). The launcher already opens the superproject for `/submodule` (`koopagit-proc` `main.rs`).
- Without `/submodule`, a path that is a gitlink (mode `160000`) in the index or in `/startrev` is also diffed as a submodule. This covers `/command:diff /path:<submodule>` from other callers.

`/startrev` and `/endrev` keep their meaning. An all-zero revision means the working tree, as `is_zero_rev` already decides.

#### 2.2 Reading the two commits (`koopagit-core`)

A new module `crates/koopagit-core/src/subdiff.rs` holds the logic. Its parsers are pure.

```rust
pub enum ChangeType { Unknown, Identical, NewSubmodule, DeleteSubmodule,
                      FastForward, Rewind, NewerTime, OlderTime, SameTime }
pub struct SubmoduleSide { pub hash: Option<String>, pub subject: String, pub ok: bool }
pub struct SubmoduleDiff {
    pub path: String,
    pub to_is_working_tree: bool,
    pub from: SubmoduleSide,
    pub to: SubmoduleSide,
    pub dirty: bool,
    pub change: ChangeType,
}
pub enum SubmoduleDiffError { NoDifference, NoDifferenceMaybeNotUpdated, Git(String) }
pub fn submodule_diff(repo: &Repo, rel: &str, start: Option<&str>, end: Option<&str>)
    -> Result<SubmoduleDiff, SubmoduleDiffError>
```

These are upstream's `GitDiff::SubmoduleDiff`, `SubmoduleDiffNull` and `GetSubmoduleChangeType`.

- **Two revisions** (`start` and `end`): `git diff-tree -r -z --end-of-options <start> <end> -- <rel>`. The old and new hashes come from the raw record. An all-zero hash means "none".
  - No output: both sides are `git rev-parse --verify --end-of-options <end>:<rel>`, so the change is Identical.
  - `start` does not resolve (a root commit's `~1`): "from" is none, and "to" is `<end>:<rel>`.
- **One revision against the working tree** (`start` only, or neither, which means `HEAD`): `git diff --submodule=short --end-of-options <start> -- <rel>`.
  - `-Subproject commit <hash>` gives "from".
  - `+Subproject commit <hash>` gives "to", and a `-dirty` suffix sets `dirty`.
  - A missing `-` line means "from" is none (a new submodule). A missing `+` line means "to" is none (a deleted submodule).
  - When the output is empty, it runs `git diff --submodule=short -- <rel>` (index against working tree). If that is empty too, the result is `NoDifference`. Otherwise it is `NoDifferenceMaybeNotUpdated`.
- **Subjects and change type.** These are read in the submodule's folder, only when it is a checked-out repository. For each hash, `git log -n1 --format=%ct%x00%s --end-of-options <hash> --` gives the time and subject. A failure sets `ok = false`, and the subject becomes git's error text. The change type follows upstream:
  - no "from" gives NewSubmodule, and no "to" gives DeleteSubmodule;
  - equal hashes give Identical;
  - if "from" is an ancestor of "to" (`git merge-base --is-ancestor`), FastForward;
  - else if "to" is an ancestor of "from", Rewind;
  - else compare the commit times: NewerTime, OlderTime or SameTime;
  - when either side is not `ok`, Unknown.
  - When the folder is not a checked-out repository, both sides are not `ok`, and the type is Unknown.

#### 2.3 The window

A new Slint component `SubmoduleDiffDialog` in `crates/koopagit-ui/ui/subdiff.slint`, exported from `dialogs.slint`, and a module `crates/koopagit-dialogs/src/subdiff.rs`. The layout follows `IDD_DIFFSUBMODULE`.

- **Window title**: `ctx.window_title("Submodule Diff")`.
- **Top line**, read-only: `Submodule "<path>"` with `/` separators.
- **Group "From"**:
  - `Revision:` with the hash in a read-only field, and a `Show log` button.
  - `Subject:` with the subject in a read-only field.
- **Group "To"**, titled `To (Working Tree)` when the "to" side is the working tree:
  - `Type:` with the change type text. Then an `Update` button and a `Show diff` button.
  - `Revision:` with the hash and `-dirty` appended when dirty, and a `Show log` button.
  - `Subject:` with the subject.
- **Change type texts**: `Unknown`, `Identical`, `New submodule`, `Delete submodule`, `Fast Forward`, `Rewind`, `Newer commit time`, `Older commit time`, `Same commit time`.
- **Colours** (upstream `OnCtlColor`):
  - The type's background is `#D3F99A` for Fast Forward, `#F9C7E5` for Rewind, `#B0DFF4` for Newer commit time, `#F4CF9F` for Older commit time, and `#DEDEDE` for the other types except Identical, with black text. Identical has no colour.
  - A subject whose side is not `ok` has a red background (`#FF0000`) and white text.
  - A dirty "to" hash has a yellow background (`#FFFF00`) and red text.
- **Show log** (both): `/command:log /path:<full submodule path> /endrev:<hash> /rev:<hash>`. A side with no hash has its button disabled.
- **Show diff**: enabled only when both sides are `ok`.
  - For Identical, it runs `/command:repostatus /path:<full submodule path>`.
  - Otherwise it runs `/command:showcompare /path:<full submodule path> /revision1:<from> /revision2:<X>`, where X is the "to" hash. X is the all-zero working tree revision when the side is dirty and the type is Unknown.
  - When the side is dirty and the type is known, the button has a drop-down with two entries, as upstream's menu button has. `Show diff` (X is the "to" hash) is the default. `Compare with working tree` sets X to the working tree.
  - Shift held while clicking adds `/alternative`.
- **Update**: shown only when a side is not `ok` or the "to" side is the working tree. It runs `/command:subupdate /bkpath:<superproject> /selectedpath:<rel>`. This is the form the Repository Browser already sends. `misc::subupdate` learns to use `/selectedpath` as its path filter when it is given.
- **F5**: reads the two commits again and updates the window in place. Upstream closes and reopens it, which looks the same to a person.
- **Escape** or closing the window ends it. The window has no OK button, as upstream has none.

Before the window opens, the errors from 2.2 show as message boxes:
- `NoDifference`: "No differences found!"
- `NoDifferenceMaybeNotUpdated`: "No differences found! Submodule may not be updated. Update submodule now?" with Yes and No. Yes runs `/command:subupdate /bkpath:<superproject>`.
- `Git(text)`: the text.

#### 2.4 Tests (Phase 2)

- `koopagit-core` parser tests: the `diff-tree -z` record, and `--submodule=short` output (both lines, only `+`, only `-`, `-dirty`).
- Change-type classification as a pure function over (hashes, ok flags, ancestor answers, times).
- Live tests with a repository that has a submodule. Tests allow `file://` with `-c protocol.file.allow=always`, as git 2.38+ needs. They cover:
  - fast-forward between two commits;
  - rewind;
  - working tree dirty;
  - a new submodule in a commit;
  - a deleted submodule against the working tree;
  - an uninitialised submodule (Unknown).
- `diffcmd` routing: a folder without `/submodule` still goes to Check for modifications. With `/submodule`, it goes to the submodule diff. This is tested through a pure routing function.

### Phase 3. Revert

#### 3.1 The command builder

`koopagit_core::fileops::revert` becomes:

```rust
pub struct RevertTarget { pub entry: StatusEntry, pub is_dir: bool, pub old_is_dir: bool }
pub struct RevertPlan { pub commands: Vec<Vec<String>>, pub submodules: Vec<String> }
pub fn revert(rev: &str, targets: &[RevertTarget]) -> Result<RevertPlan, String>
```

The caller fills `is_dir` and `old_is_dir` from the working tree: whether the path, and the old path of a rename, is a folder now. The function stays pure. The rules follow `RevertProgressCommand.cpp`:

- **A rename whose old path is a folder** stops the whole revert with `Err`. The message is:

  > Revert failed:
  > Cannot revert renaming of "<path>". A directory with the old name "<old path>" exists.

- **A rename whose new path is a folder** (a renamed submodule) is moved back after the other steps:
  - `git mv [-f] -- <new> <old>`, with `-f` only when the two names differ only in letter case;
  - then `git checkout -f --end-of-options <rev> -- <old>`.
- **Other renames, added, copied, deleted and modified rows** work as today. `rev` replaces the hard-coded `HEAD`.
- **The order** stays: unstage, delete, checkout, add. The submodule moves come last.
- **`submodules`** lists each target that is a folder, or a rename whose new path is a folder. Each entry is the path to diff afterwards: the old path for a rename, the path otherwise.

Both callers use it: the Revert dialog (`dialogs/fileops.rs`, `rev = "HEAD"`), and the file list's Revert (`rev` is `HEAD`, or `HEAD~1` when amending). The file list's separate amend builder is removed. On `Err`, the caller shows the message in a message box and runs nothing.

#### 3.2 "Handle submodules"

When `submodules` is not empty, the progress window gets a post button `Handle submodules`, shown only on success. It launches, for each entry in order:

```
/command:diff /submodule /startrev:<rev> /endrev:0000000000000000000000000000000000000000 /path:<full path>
```

That is a Submodule Diff window (Phase 2) from the revert revision to the working tree, for each submodule. `PostAction` gets `more: Vec<Invocation>`, which are launched after its `invocation`. Every existing `PostAction` constructor leaves it empty.

#### 3.3 The Revert dialog's note

The `FileListDialog` already has a `note-text` property. `dialogs::fileops::revert` sets it to `Note: the folder contains unversioned items` when both of these hold:
- the setting `UnversionedAsModified` is on;
- `repo.status(StatusOptions::with_unversioned(), …)` finds an unversioned file under the selected paths.

Otherwise the note is empty. It is checked again on each refresh (F5), as upstream's `RevertThread` does.

#### 3.4 Tests (Phase 3)

`fileops::revert` unit tests cover:
- a renamed submodule (`mv -- new old`, then `checkout`);
- a case-only rename (`mv -f`);
- a rename whose old path is a folder, which gives `Err` with the exact message;
- `rev = "HEAD~1"`;
- the `submodules` list.

The existing revert tests change to the new signature.

A live test reverts a renamed submodule in a fixture repository. Afterwards the submodule is back at its old path.

## To-dos

None.

## Decisions

### Decision 1: Which rows are merge-combined rows, given that the Log lists only first-parent changes?

- **Mark files that changed against every parent (`git diff-tree -c`).** The list stays as it is. Those rows get `MERGE_MASK` and offer "Three way diff". This is one extra git call for a merge commit.
- **List the merge's files once per parent, with "Diff with parent N" groups, as upstream does.** This is faithful, but the shared file list has no group headers. It is a separate change to the Log.
- **Only add the field and the label.** Nothing sets the flag, so "Three way diff" never shows.

**Recommended:** mark files that changed against every parent.
**Chosen:** mark files that changed against every parent.
**Why:** it makes "Three way diff" reachable on the rows where a three-way view helps, without a new list feature. Upstream's own header for merge rows ("Merged Files") has the same meaning. The per-parent groups can follow as their own item.

### Decision 2: How does Compare diff a deleted or added row against an empty file?

- **In the dialog's process, with `start_diff` on an extracted blob and an empty temp file.** No new launcher option.
- **A new launcher option for an empty side.** TortoiseGitProc has no such option, so it would be a KoopaGit-only command line.

**Recommended:** in the dialog's process.
**Chosen:** in the dialog's process.
**Why:** `start_diff` already starts the viewer as its own process, so nothing blocks. The launcher's command names and options stay those of TortoiseGit.

### Decision 3: Where does the three-way diff open?

- **The merge tool, with BASE, REMOTE and LOCAL from the merge base and the two parents.** This is upstream's `StartExtMerge` call.
- **A plain two-way diff against the first parent.** This is what "Compare with base" already does, so the entry would add nothing.

**Recommended:** the merge tool.
**Chosen:** the merge tool.
**Why:** it is what TortoiseGit does, and `conflicteditor` already has the code that starts KoopaGitMerge or an external merge tool with four files.

### Decision 4: How is one unified diff for several rows built and shown?

- **One concatenated text from one git command per row, shown in one `koopagit-merge /diff:` process.** This is upstream's loop.
- **One `git diff` with every path at once.** This does not work when rows need different revisions (merge rows, parent rows, a root commit).

**Recommended:** one command per row, then concatenated.
**Chosen:** one command per row, then concatenated.
**Why:** it matches upstream row by row, and the viewer process is what the Log already uses for its combined diffs.

### Decision 5: Where does the LFS lock state come from, and what happens when it cannot be read?

- **`git lfs locks --json`, loaded in the background on each list refresh. When it fails, both entries show.** This is upstream's command and its hidden-column behaviour.
- **The same, with a message box when the load fails.** Upstream shows "Failed to get LFS locks file list". Without a reachable LFS server, that message would come with every refresh.
- **Add the "LFS Lock Owner" column too.** This is a column feature the issue does not ask for.

**Recommended:** the background load with no message on failure.
**Chosen:** the background load with no message on failure.
**Why:** the menu gets the real state whenever the server answers. A failure falls back to the behaviour upstream has without the column, without repeating an error the person cannot act on from the menu.

### Decision 6: Where does the JSON from `git lfs locks` get parsed?

- **`serde_json::Value` in `koopagit-core`.** It is already in `Cargo.lock`.
- **The plain text output of `git lfs locks`.** Its columns are padded with spaces, so a path that ends with a space cannot be read back reliably.

**Recommended:** `serde_json::Value`.
**Chosen:** `serde_json::Value`.
**Why:** it reads the same output upstream reads, with no new crate in the lock file.

### Decision 7: How does the "to" commit of a working-tree submodule diff get read?

- **`git diff --submodule=short <rev> -- <path>`, then the index against the working tree when that is empty.** These are upstream's commands, and they give the `-dirty` flag.
- **`gix` reads of the index and the submodule's HEAD.** The dirty state would then need its own status walk in the submodule.

**Recommended:** upstream's git commands.
**Chosen:** upstream's git commands.
**Why:** the dialog opens once per click, so speed does not matter, and git already decides "dirty" the way TortoiseGit shows it.

### Decision 8: How does a submodule diff reach the new window from the file list and from Revert?

- **Through `/command:diff /submodule`**, which the file list, the "Handle submodules" button and other callers all launch.
- **Open the window inside the calling dialog's process.** Each caller would need its own code to open it.

**Recommended:** through `/command:diff /submodule`.
**Chosen:** through `/command:diff /submodule`.
**Why:** it is the command line TortoiseGit uses (`RevertProgressCommand` builds exactly this), and a crash in the new window cannot take down the dialog that opened it.

### Decision 9: Does "Show log of submodule" in the Compare Revisions window change too?

- **Yes, with the same lookup at `rev2`.** spec-menus §1.7 says that entry opens the log "at its recorded hash".
- **No, only the file status list.**

**Recommended:** yes.
**Chosen:** yes.
**Why:** it is the same entry with the same defect, and the lookup is shared. Fixing one of the two would leave the menus behaving differently.

### Decision 10: How does the "Handle submodules" button open several windows?

- **`PostAction` gets a list of further invocations.** One button launches one diff per submodule, as upstream's callback does.
- **One post button per submodule.** This is not what upstream shows, and the number of buttons would grow with the selection.

**Recommended:** a list of further invocations on `PostAction`.
**Chosen:** a list of further invocations on `PostAction`.
**Why:** it gives upstream's single button, and every other post action stays as it is.

### Decision 11: How is a renamed submodule's revert planned, given that the plan depends on the working tree?

- **The caller passes `is_dir` and `old_is_dir`, and `fileops::revert` stays pure and returns `Result`.**
- **`fileops::revert` looks at the disk itself.**

**Recommended:** the caller passes the folder facts.
**Chosen:** the caller passes the folder facts.
**Why:** the builder keeps its unit tests with no file system. Both callers already know the working tree path.
