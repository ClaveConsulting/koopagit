# KoopaGitMerge command line: three-way without /merged, /readonly, /saverequired, /patchpath, /oneway, /createunifieddiff

Issue: #93

## Goal

`koopagit-merge` accepts TortoiseGitMerge's command line, so callers and scripts written for
upstream work the same way:

1. `/base /mine /theirs` without `/merged` opens the three-way view. Theirs is no longer dropped.
   Saving writes the merged result into the mine file, as upstream does.
2. `/readonly` (and `/blame`) open the viewer read-only. Without them, a mine file that is
   read-only on disk also opens read-only. The temp-folder rule stays for the other cases.
3. `/saverequired` and `/saverequiredonconflicts` make the close question appear even without
   edits, with upstream's rule for conflicts. The exit code follows upstream: 1 when the
   three-way view closes with an unresolved conflict, else 0.
4. Every switch upstream reads is parsed. `/oneway`, `/blame`, `/reversedpatch`, the reflected
   names and the Windows-only switches are accepted with the nearest behaviour. Each difference
   has a row in `docs/divergences.md`.
5. `/createunifieddiff /origfile: /modifiedfile: [/outfile:]` writes a patch without a window.
   The two-way window gets upstream's "Create patch file" command.
6. `/diff:` with `/patchpath:` (or `/wc`), and `/patchpath:` alone, open a patch review window:
   the files of the patch, each shown against the given folder. Apply Patches' "Review Patch"
   and the shell's "Review/apply single patch..." reach it. Applying stays a divergence.
7. A `/diff:` patch that is not valid UTF-8 is shown, decoded like KoopaGitMerge's files.
8. No arguments opens upstream's Open dialog. `/?` and `/help` show upstream's help text.

The argument parser is a pure function in `koopagit-core`, with a table test of every switch.

The work has three phases, in this order. Each phase ships on its own and leaves the tree green:

- **Phase 1**: the parser, the three-way view without `/merged`, read-only, save required, exit
  codes, `/createunifieddiff` and "Create patch file", the non-UTF-8 patch, `/?`.
- **Phase 2**: the patch review window.
- **Phase 3**: the Open dialog.

## What is wrong today

Line numbers are from commit 6a879ae.

- `crates/koopagit-dialogs/src/diffcmd.rs:437` `merge_app` reads only `/base /mine /theirs
  /merged /basename /minename /theirsname /mergedname /line /diff /patchfile
  /deletebasetheirsmineonclose`. With `/base /mine /theirs` and no `/merged` it falls to the
  `(base, mine)` arm and shows a two-way diff: theirs is dropped.
- `diffcmd.rs:391` passes `/saverequired` to the conflict editor, and nothing reads it.
- `diffcmd.rs:461` reads the `/diff:` patch with `read_to_string`, so a patch with one byte that
  is not UTF-8 fails with an error box.
- `crates/koopagit-dialogs/src/viewers.rs:480` decides that a side is writable when it is a file
  outside `std::env::temp_dir()`. Nothing on the command line can change it.
- `crates/koopagit-dialogs/src/applypatch.rs:248` and `crates/koopagit-shell/src/menu.rs:1130`
  send `/patchpath:`. `merge_app` ignores it, so "Review Patch" only shows the patch text, and
  `/patchpath:` alone shows the usage box.
- `crates/koopagit-core/src/launcher.rs:91` `Invocation::parse` refuses a bare argument, so
  upstream's `TortoiseGitMerge base mine [theirs]` form fails.
- No arguments, `/?` and `/help` show the KoopaGit usage box.
- The conflict editor returns 0 when the file was saved and 1 otherwise (`viewers.rs:1399`).
  Upstream returns 1 only when a conflict is still unresolved at close.

## How TortoiseGitMerge does it

Read from `src/TortoiseMerge/TortoiseMerge.cpp` (`InitInstance`, `ExitInstance`),
`MainFrm.cpp` (`LoadViews`, `CheckForSave`, `FileSave`, `OnEditCreateunifieddifffile`),
`BaseView.h`, `AppUtils.cpp` (`CreateUnifiedDiff`), `src/Resources/TortoiseMergeENG.rc` and
`doc/source/en/TortoiseMerge/tme_app_automation.xml` upstream.

**Switches `InitInstance` reads**, in its order:

| Switch | Effect upstream |
|---|---|
| `/?`, `/help` | A message box with `IDS_COMMANDLINEHELP`, caption "TortoiseGitMerge"; no window. Checked first. |
| `/groupuuid:` | Windows taskbar grouping. |
| `/base:` `/basename:` `/basereflectedname:` | Base file, its title, its repository-relative name. |
| `/theirs:` `/theirsname:` `/theirsreflectedname:` | Theirs file, title, relative name. |
| `/mine:` `/minename:` `/minereflectedname:` | Mine file, title, relative name. |
| `/merged:` `/mergedname:` `/mergedreflectedname:` | Merged (target) file, title, relative name. |
| `/patchpath:` | The folder a patch applies to. |
| `/patchoriginal:` `/patchpatched:` | Words added to the titles of a patched file's two sides. |
| `/diff:` | A unified diff file to review against `/patchpath`. |
| `/oneway` | One-pane view. A `/diff:` turns it off again. |
| `/reversedpatch` | The patch is applied in reverse. |
| `/saverequired` | Closing asks to save even without edits. |
| `/saverequiredonconflicts` | Keeps `/saverequired` when the file has conflicts. |
| `/deletebasetheirsmineonclose` | Deletes base, theirs and mine on close. |
| `/wc` | With `/diff:` and no `/patchpath:`: the patch folder is the patch file's folder. |
| `/createunifieddiff` `/origfile:` `/modifiedfile:` `/outfile:` | Writes a patch and exits (below). The key is `/outfile`, not `/outputfile`. |
| `/line:` | The line to show (1-based). |
| `/readonly` | Read-only (below). |
| `/blame` | Blame comparison mode; also forces read-only. |
| `/resolvemsghwnd:` `/resolvemsgwparam:` `/resolvemsglparam:` | A window to notify after "Mark as resolved". |

`/title:`, `/nosvnresolve`, `/yourname:` and `/theirname:` are not read by TortoiseGitMerge.
`CCmdLineParser` ignores every key nobody asks for.

**Bare arguments.** Only when neither `/base` nor `/mine` is given: with 2 or 3 bare arguments,
the first is base and the second mine (both must exist, else neither is set), and the third is
theirs when it exists. With 1 bare argument, it fills "My file" of the Open dialog.

**Choosing the view** (`LoadViews`): base, mine and theirs give the three-way view (left theirs,
right mine, bottom merged; only the bottom is writable). Base and mine give the two-way view
(right writable), or one pane with `/oneway`. When `/merged` is not given, the merged file is the
mine file, so a save writes into mine. When no base is given and there is no patch, the Open
dialog shows (`OnFileOpen`).

**`/readonly`.** The documentation says: "Prevents the file from being edited. That means the
editing capabilities of TortoiseGitMerge are disabled." The code sets `m_bReadOnly` from the
switch, from `/blame`, and from the read-only attribute of the mine file. In the code read,
`m_bReadOnly` only turns off "Mark as resolved".

**Save required.** `HasUnsavedEdits()` is true when the bottom or right view has edits, or when
`m_bSaveRequired` is set, so `/saverequired` makes the close question appear without edits. At
the end of `LoadViews`, `if (m_bHasConflicts && !m_bSaveRequiredOnConflicts) m_bSaveRequired =
false;`. A save clears it.

**Exit code.** `ExitInstance` returns 1 when `CheckResolved()` found a conflicted line in the
merged view as the window closed, else 0. `/saverequired` does not change it.

**`/createunifieddiff`** runs before any window, and only when `/origfile` and `/modifiedfile`
are both given. Without `/outfile` a save dialog ("Save as...") asks for the file; when that is
cancelled, the normal start continues. It runs `git diff --no-index [--unified=N] -- <orig>
<modified>` into the file, with N from `TortoiseGitMerge\ContextLines` (default -1: no option).
Git exit codes 0 and 1 count as success. On the command line a failure is silent.

**"Create patch file"** (`ID_EDIT_CREATEUNIFIEDDIFFFILE`, File menu, after "Mark as resolved")
is enabled only in the two-way view. It asks for a file (title "Save as...", filter
"Patchfiles (*.diff, *.patch)", default extension `diff`), runs the same `git diff --no-index`
on the two files on disk, and shows "Failed to create patch.\n<git's error>" on failure. When
both reflected names are known and the output starts with `diff --git ` and `index `, it rewrites
the `diff --git`, `---` and `+++` lines to `"a/<base reflected>"` and `"b/<mine reflected>"`.

**Patches.** With `/diff:` and `/patchpath:` the file-patches pane lists the files of the patch,
in red when a file does not apply. Selecting a file shows the original file against the patched
one. "Patch all" and "Patch selected" apply. `/diff:` without `/patchpath:` and without `/wc`
asks for a folder. `/patchpath:` without `/diff:` asks for a patch file ("Apply Patch...", filter
"Patchfiles (*.diff, *.patch)").

**The Open dialog** (`IDD_OPENDLG`, caption "TortoiseGitMerge"): radio "&Merging" with "Base
file:", "Their file:", "My file:" (each with a Browse... button), radio "&Apply unified diff"
with a checkbox "Use Unified Diff from &clipboard", "Diff file:" and "Directory:" (each with a
Browse... button), and OK, Cancel, Help.

## Design

### Phase 1: the parser (`koopagit-core`, new module `mergeargs.rs`)

```rust
pub struct MergeArgs {
    pub base: Option<PathBuf>, pub mine: Option<PathBuf>,
    pub theirs: Option<PathBuf>, pub merged: Option<PathBuf>,
    pub base_name: Option<String>, pub mine_name: Option<String>,
    pub theirs_name: Option<String>, pub merged_name: Option<String>,
    pub base_reflected: Option<String>, pub mine_reflected: Option<String>,
    pub theirs_reflected: Option<String>, pub merged_reflected: Option<String>,
    pub diff: Option<PathBuf>, pub patch_path: Option<PathBuf>,
    pub patch_original: Option<String>, pub patch_patched: Option<String>,
    pub wc: bool, pub one_way: bool, pub reversed_patch: bool,
    pub save_required: bool, pub save_required_on_conflicts: bool,
    pub delete_on_close: bool, pub read_only: bool, pub blame: bool,
    pub line: Option<usize>,
    pub create_unified_diff: Option<UnifiedDiffArgs>,
    pub help: bool,
}
pub struct UnifiedDiffArgs { pub orig: PathBuf, pub modified: PathBuf, pub out: Option<PathBuf> }

pub enum MergeMode {
    Help,
    CreateUnifiedDiff(UnifiedDiffArgs),
    /// `/diff:` alone: the unified-diff viewer (KoopaGitUDiff).
    ShowPatch { diff: PathBuf },
    /// `diff: None` asks for the patch file; `folder` is where it applies.
    ReviewPatch { diff: Option<PathBuf>, folder: PathBuf },
    ThreeWay,        // base, mine, theirs; merged optional
    TwoWay,          // base, mine; merged optional
    Open,            // the Open dialog, "My file" filled from `mine`
}

pub fn parse(args: &[OsString], exists: impl Fn(&Path) -> bool) -> Result<MergeArgs>;
impl MergeArgs { pub fn mode(&self) -> MergeMode; }
```

- `parse` is pure: it does no I/O, and `exists` answers the bare-argument rule's file checks.
- When every argument is bare (none starts with `/` or `-`), the bare rule above applies. Two or
  three bare arguments set base, mine and theirs; one sets mine. Otherwise the arguments go
  through `Invocation::parse`, which keeps its grammar: a bare argument mixed with switches is
  an error, shown in a message box as today.
- An empty value counts as absent, as `merge_app` does now. `/patchfile:` stays an alias of
  `/diff:` (KoopaGit's own callers no longer send it, but scripts may). `/line:` below 1 is
  absent. `/blame` sets `read_only` too.
- Keys `parse` does not know (such as `/title:`, `/nosvnresolve`, `/groupuuid:`,
  `/resolvemsghwnd:`) are ignored, as `CCmdLineParser` does. They do not appear in `MergeArgs`.
- `PATH_KEYS` in `launcher.rs` gains `patchpath`, `origfile` and `modifiedfile`, so these
  values may be paths that are not UTF-8.

`mode` follows `InitInstance`'s order:

1. `help` gives `Help`.
2. `create_unified_diff` (set only when `/createunifieddiff`, `/origfile` and `/modifiedfile` are
   all present) gives `CreateUnifiedDiff`. When its `out` is absent, `merge_app` asks for the file
   first. When the person cancels, `merge_app` continues as if the switch were absent.
3. `diff` with `patch_path`: `ReviewPatch { diff, folder: patch_path }`. `diff` with `wc` and no
   `patch_path`: `ReviewPatch` with the patch file's folder. `diff` alone: `ShowPatch`.
4. `patch_path` without `diff`: `ReviewPatch { diff: None, .. }`.
5. Base, mine and theirs: `ThreeWay`. Base and mine: `TwoWay`.
6. Otherwise `Open`.

`/oneway` is turned off by `/diff:`, as upstream. Its effect on the views is in Phase 1's
divergences.

### Phase 1: `merge_app` (`koopagit-dialogs`, `diffcmd.rs`)

`koopagit-merge`'s `main` passes the raw arguments to `mergeargs::parse` with
`|p| p.exists()`, then calls `merge_app(&MergeArgs)`. The file claims and the delete-on-close
list stay as they are. `merge_app` dispatches on `mode()`:

- **`Help`**: `msgbox::info("KoopaGitMerge", HELP_TEXT)`, exit 0. `HELP_TEXT` is
  `IDS_COMMANDLINEHELP`: "Valid command line options are:" and then one line each for
  `/base:<path to base file>`, `/basename:<name to show on the view title>`,
  `/theirs:<path to their file>`, `/theirsname:<name to show on the view title>`,
  `/mine:<path to your file>`, `/minename:<name to show on the view title>`,
  `/merged:<path to resulting merged file>`, `/mergedname:<name to show on the view title>`,
  `/diff:<path to unified diff file>`, `/patchpath:<path to folder>`, `/saverequired`,
  `/saverequiredonconflicts`, `/oneway <forces the one-way view>`,
  `/line:<line number to jump to>`.
- **`CreateUnifiedDiff`**: see below. No window.
- **`ShowPatch`**: the patch is read as bytes and decoded with `TextFile::load`'s rule (UTF-8,
  else Windows-1252, for display only), then shown in `viewers::run_udiff` as today.
- **`ReviewPatch`**: Phase 2. Until Phase 2 lands, `ReviewPatch` with a `diff` behaves as
  `ShowPatch`, and without one shows the usage box of today.
- **`ThreeWay`**: with `merged`, the conflict editor on the merged file's markers, as today.
  Without `merged`, the conflict editor on a merge of the three files (below).
- **`TwoWay`**: `viewers::run_diff` with the new options (below).
- **`Open`**: Phase 3. Until Phase 3 lands, the usage box of today.

### Phase 1: three-way without `/merged`

`viewers::ConflictArgs` gets a source:

```rust
pub enum ConflictSource {
    /// A file with conflict markers; it is also the save target.
    Markers(PathBuf),
    /// Three files; the save target is `mine`.
    Files { base: PathBuf, mine: PathBuf, theirs: PathBuf },
}
```

For `Files`, the conflict editor runs `git merge-file -p --diff3 -L <mine title> -L <base title>
-L <theirs title> <mine> <base> <theirs>` through `Git::command` in the mine file's folder. It
reads stdout as raw bytes and parses them with `conflict::parse`, exactly as it parses a merged
file. Exit codes 0 and up are the number of conflicts and count as success. A negative code, or
no git, shows the error in a message box (caption "KoopaGitMerge") and exits 1.

The rest of the conflict editor is unchanged, with these differences for `Files`:

- Save writes the result into the mine file.
- The window counts as modified when the rendered result differs from the mine file's bytes.
  So a merge without conflicts can be saved at once, and closing asks to save it.
- After a save there is no "Mark the file as resolved?" question, since mine is not a conflicted
  file in a repository. The window stays open, as after "Not now".
- The titles: left `/theirsname` (else the theirs path), right `/minename` (else the mine path),
  bottom `/mergedname` (else the mine path).

### Phase 1: read-only

One rule decides whether the target can be edited, in `viewers`:

```rust
pub fn target_writable(target: &Path, read_only_switch: bool, temp_root: &Path) -> bool
```

It is false when `read_only_switch` is set (`/readonly` or `/blame`), when `target` is read-only
on disk (`metadata().permissions().readonly()`) or is not a file, and when `target` lies inside
`temp_root` (the temp-folder rule of today). `temp_root` is `std::env::temp_dir()`, as today.

- **Two-way**: the right side's target is `/merged` when given, else `/mine`. The left side is
  editable only when it passes the same rule and no switch is set. When the right side is not
  writable, Save is off and the block commands do nothing, as today for a temp file.
- **Two-way with `/merged`**: Save writes the right side's text into the merged file instead of
  the mine file. Nothing else changes.
- **Three-way**: with `/readonly` or `/blame`, `cannot_save` returns "KoopaGitMerge cannot save
  this file: it was opened read-only." The choice commands still change the preview, as they do
  for a read-only encoding today, so a person can look at a resolution. "Mark as resolved" is
  never offered. `read_only` on the window is set, so closing asks nothing, and
  `/saverequired` has no effect.

### Phase 1: save required and exit codes

- **Two-way**: when `save_required` is set and the right side is writable (else it has no
  effect), `save_prompt` is
  asked as if the right side were modified: "Save", "Quit", "Cancel". "Save" writes the right
  side. A save clears `save_required`. `save_required_on_conflicts` does nothing here, since a
  two-way view has no conflicts.
- **Three-way**: when the file has at least one conflict block and `save_required_on_conflicts`
  is not set, `save_required` is dropped after loading, as upstream. Otherwise it makes the
  window count as modified until a save. Saving with unresolved conflicts still shows the
  "resolve first" error of today (an existing divergence).
- **Exit code**: the conflict editor returns 1 when at least one block is still unresolved as
  the window closes, else 0. The two-way view, the unified-diff viewer, the patch review, the
  Open dialog, `/?` and a successful `/createunifieddiff` return 0. An error shown in a message
  box returns 1, as today. No KoopaGit caller reads the exit code today, so nothing else changes.

### Phase 1: `/createunifieddiff` and "Create patch file"

A shared function in `koopagit-dialogs` (`diffcmd.rs`):

```rust
pub fn create_patch(orig: &Path, modified: &Path, out: &Path, context: u32,
                    reflected: Option<(&str, &str)>) -> Result<(), String>
```

- It runs `git diff --no-index [--unified=<context>] -- <orig> <modified>` through
  `Git::command` in the current folder, and writes stdout's bytes to `out`.
  `--unified` is passed only when `context` is not `u32::MAX`. `context` comes from
  `Settings::dword(r"TortoiseGitMerge\ContextLines", u32::MAX)`.
- Git exit codes 0 and 1 are success. Any other code returns git's stderr.
- With `reflected = Some((base, mine))`, when the output's first line starts with `diff --git `
  and its second with `index `, a pure function `reflect_headers` (in `koopagit-core`, `diff.rs`)
  rewrites the first line to `diff --git "a/<base>" "b/<mine>"`, and the `---` and `+++` lines
  to `--- "a/<base>"` and `+++ "b/<mine>"`. Otherwise the output is written unchanged.

On the command line, `CreateUnifiedDiff` asks for `out` when it is absent with
`pick::save_file("Save as...", …)`, which gains an optional filter: "Patchfiles" with `diff` and
`patch`, then "All Files". It calls `create_patch` with no reflected names. On failure it writes
"Failed to create patch.\n<error>" to stderr and exits 1.

In the two-way window, the pane's "More" menu gets "Create patch file" after "Ignore case",
before the Save entry. It shows only in KoopaGitMerge's two-way window, through a new
`DiffPane.can-create-patch` property that the Log and Compare Revisions panes leave off. It asks
for the file with the same save dialog, proposing `<mine file name>.diff`, and calls
`create_patch` on the two files on disk with the reflected names of `/basereflectedname` and
`/minereflectedname` when both are given. A failure shows "Failed to create patch.\n<error>" in
the notice bar as an error. Like upstream, it diffs the files on disk, not unsaved edits.

`koopagit_core::diff::unified` stays as it is: upstream builds the patch with git, so this item
does not use it.

### Phase 2: the patch review window

A new window, `PatchReview` in `crates/koopagit-ui/ui/viewers.slint`, title
`<patch file name> - KoopaGitMerge`, run by `viewers::run_patch_review(args)`.

- **No patch file** (`/patchpath:` alone): `pick::open_file` asks first, with title "Apply
  Patch..." and the "Patchfiles" filter. Cancel exits 0 without a window.
- **Layout**: the file list on the left (a draggable divider, width remembered as
  `PatchReview\list`), and the shared diff pane on the right. The list has one row per file in
  the patch, with its path relative to the folder and its state: "Applies", "Does not apply"
  (in the theme's error colour, as upstream's red) or "Added" / "Deleted".
- **Files**: `git apply --numstat -z <patch>` lists the paths. Each file is prepared on a worker
  thread in order: its original is copied from the folder into its own new temp folder under
  the KoopaGit temp root, at the same relative path, and `git apply [-R] --include=<path>
  <patch>` runs there (`-R` with `/reversedpatch`). The git command runs with
  `GIT_CEILING_DIRECTORIES` set to the temp folder's parent, so git treats the patch like GNU
  patch, outside any repository. A non-zero exit marks the row "Does not apply" and keeps git's
  stderr for the status line. The temp folders are deleted when the window closes.
- **Selecting a row** shows the original (left) against the patched copy (right) in the diff
  pane, read-only, with the pane's colouring, folding and toolbar. With `/reversedpatch` the
  sides swap, as upstream's `PatchFile`. A file that does not apply shows the original on both
  sides and git's message in the status line. The first row is selected when the window opens.
- **Titles**: left `<path> <patchoriginal>` and right `<path> <patchpatched>` when the switches
  are given. Without them the left title is `<path>` and the right `<path> (patched)`.
- **Not offered**: "Patch all", "Patch selected" and saving the patched file. The
  `docs/divergences.md` row for `/diff:` says so.

### Phase 3: the Open dialog

A new window, `MergeOpen` in `viewers.slint`, title "KoopaGitMerge", with upstream's controls in
upstream's order:

- Radio "&Merging", with "Base file:", "Their file:" and "My file:", each a text field with a
  "Browse..." button (`pick::open_file`).
- Radio "&Apply unified diff", with the checkbox "Use Unified Diff from &clipboard" (always
  disabled; see Decision 7), "Diff file:" with "Browse...", and "Directory:" with "Browse..."
  (`pick::folder`).
- OK and Cancel. The fields of the radio that is not chosen are disabled.

"My file" is filled from a single bare argument or from `/mine:`, and "Base file" and "Their
file" from `/base:` and `/theirs:` when given. OK is enabled when "Merging" has a base and a my
file, or "Apply unified diff" has a diff file and a directory. OK closes the dialog and runs the
matching view in the same process, with the other switches of the command line: `ThreeWay` when
"Their file" is filled, else `TwoWay`, or `ReviewPatch`. A path that does not exist shows "The
file <path> does not exist." in the dialog's notice line and keeps it open. Cancel exits 0.

### `docs/spec` and `docs/divergences.md`

- A new `docs/spec/spec-merge.md` holds the switch table, the bare-argument rule, the view
  choice, save required, the exit code and `/createunifieddiff`, from "How TortoiseGitMerge does
  it" above.
- `docs/divergences.md`, "Diff, merge and blame viewers":
  - The `/diff:<patch>` row (line 77) says: `/diff:` alone shows KoopaGitUDiff (upstream asks for
    a folder), and the patch review does not apply patches ("Patch all", "Patch selected" and
    saving are not offered). It uses git's default path stripping (`-p1`); upstream guesses the
    strip level.
  - A new row "KoopaGitMerge command line": `/oneway` shows the two-way view, since the diff pane
    has no one-pane layout, and the `OnePane` setting is not read. `/blame` only makes the view
    read-only; it does not compare blame output in blame mode. `/line:` is honoured only in the
    two-way view. `/groupuuid:` and `/resolvemsg*` are ignored, since they are Windows window
    messages. A bare argument mixed with switches is an error. A failed `/createunifieddiff`
    exits 1 with the error on stderr, where upstream fails silently.
  - A new row "KoopaGitMerge `/readonly`": the view cannot be edited or saved, as upstream's
    documentation says. Upstream's code only turns off "Mark as resolved".
  - A new row "Three-way view without `/merged`": the merge is computed with `git merge-file
    --diff3`, and the conflict editor shows its markers (the existing "Conflict editor" row's
    approach). There is no "Mark as resolved" question after a save.
  - A new row "KoopaGitMerge Open dialog": no Help button (KoopaGit dialogs have none yet), and
    the clipboard checkbox is always disabled.

### Tests

- `mergeargs`: a table test with one row per switch of the table above, plus the ignored keys,
  each giving the expected `MergeArgs` field. A second table covers `mode()`: help first;
  `/createunifieddiff` without `/modifiedfile` falls through; `/diff` alone, with `/patchpath`,
  with `/wc`; `/patchpath` alone; three-way with and without `/merged`; two-way; `/mine` alone
  gives `Open`; no arguments give `Open`; `/oneway` with `/diff` is off. Bare arguments: 1, 2
  and 3 (with `exists` saying yes or no for each), and a bare argument mixed with switches
  giving an error. Empty values count as absent. A path value that is not UTF-8 is kept.
- `target_writable`: the switch, a read-only file, a missing file, a file in the temp root, a
  plain writable file.
- `reflect_headers`: a `git diff --no-index` output is rewritten; output not starting with
  `diff --git ` / `index ` is left as it is.
- `create_patch`: with a real git, two temp files give a patch whose `@@` lines match, exit code
  1 counts as success, a missing original returns git's error, and `context` 0 passes
  `--unified=0`.
- Three-way without `/merged`: with a real git, a clean merge parses to no conflict blocks and
  counts as modified against mine; a conflicting merge parses to one block with its base section;
  the save writes into mine.
- Save required: the two-way prompt choices with `save_required` and no edits; the three-way rule
  that drops `save_required` with conflicts unless `save_required_on_conflicts`.
- Exit code: a pure function from the conflict choices at close gives 1 with an unresolved block
  and 0 otherwise.
- `ShowPatch`: a patch holding `0xFF` decodes to "ÿ" instead of failing.
- Phase 2: with a real git, a two-file patch against a temp folder gives one "Applies" row and
  one "Does not apply" row; `/reversedpatch` swaps the sides; the temp folders are gone after
  the window's cleanup runs.
- Phase 3: a pure function from the dialog's fields to the `MergeMode` it runs, and the OK
  enable rule.

## Out of scope

- Applying a patch from the review window.
- A one-pane diff layout for `/oneway`.
- Blame-mode comparison for `/blame`.
- A Help button in the Open dialog (it comes with the Help work of #77).

## To-dos

None.

## Decisions

### Decision 1: How is the three-way view without `/merged` computed?

- **`git merge-file -p --diff3` into the existing conflict editor.** The editor already parses
  conflict markers, with a base section, and keeps each line's bytes. One git call, no new
  merge code.
- **A three-way merge in `koopagit-core`.** A diff3 written in Rust, with base, theirs and mine
  aligned in three panes like upstream's view. It is a new merge engine and a new window.

**Recommended:** `git merge-file -p --diff3` into the existing conflict editor.
**Chosen:** `git merge-file -p --diff3` into the existing conflict editor.
**Why:** the settled backend sends work like this to git, and the conflict editor's
marker-based view is already the recorded divergence for the three-way view.

### Decision 2: What does `/readonly` do?

- **What upstream's documentation says.** Editing and saving are off in every view.
- **What upstream's code does.** Only "Mark as resolved" is off; the target view stays editable.

**Recommended:** what upstream's documentation says.
**Chosen:** what upstream's documentation says.
**Why:** callers pass `/readonly` to prevent edits, the documentation is the contract they read,
and the issue asks the switch to decide writability. The code's narrower effect is recorded as a
divergence.

### Decision 3: Does the temp-folder rule stay when `/readonly` is absent?

- **Keep it, after the switch and the file's read-only flag.** Temp revision files stay
  read-only, as today.
- **Drop it, as upstream.** Any right side can be edited and saved unless `/readonly` is given.

**Recommended:** keep it, after the switch and the file's read-only flag.
**Chosen:** keep it, after the switch and the file's read-only flag.
**Why:** KoopaGit's callers do not pass `/readonly` for extracted revisions, so dropping the rule
would let a person save edits into a temp file that is deleted on close.

### Decision 4: How is the unified diff created?

- **`git diff --no-index`, as upstream's `CreateUnifiedDiff`.** Same output, same headers, same
  `ContextLines` setting, binary files handled by git.
- **`koopagit_core::diff::unified`.** No git process, but its headers, context and binary
  handling differ from upstream's output.

**Recommended:** `git diff --no-index`.
**Chosen:** `git diff --no-index`.
**Why:** scripts written for upstream expect git's patch format, and the issue only pointed out
that the internal function exists.

### Decision 5: How does the patch review get the patched files?

- **`git apply --include=<path>` on a temp copy of each file, outside any repository.** Git
  parses the patch and reports a failure per file.
- **A patch parser and applier in `koopagit-core`.** Full control over strip levels and fuzz, but
  a new parser for a review-only feature.

**Recommended:** `git apply` on a temp copy.
**Chosen:** `git apply` on a temp copy.
**Why:** git already handles every patch format KoopaGit writes, and the review never touches the
folder's files.

### Decision 6: What does a bare argument mixed with switches do?

- **An error, as `Invocation::parse` does today.** One grammar for every KoopaGit binary.
- **Ignored, as `CCmdLineParser` does.** Closer to upstream, but a second grammar.

**Recommended:** an error.
**Chosen:** an error.
**Why:** upstream only uses bare arguments when there are no switches, and that case is handled;
the mixed case is a typo, and an error tells the person about it.

### Decision 7: What does the Open dialog's clipboard checkbox do?

- **Always disabled.** Shown in its place, with a divergence row.
- **Enabled when the clipboard holds a patch.** Needs a clipboard read and a rule for what counts
  as a patch, since KoopaGit writes no `TGIT_UNIFIEDDIFF` clipboard format.

**Recommended:** always disabled.
**Chosen:** always disabled.
**Why:** upstream enables it only for its own clipboard format, which nothing in KoopaGit writes.

### Decision 8: What does a failed `/createunifieddiff` return?

- **Exit 1 with the error on stderr.** A script can see the failure.
- **Exit 0 and say nothing, as upstream.**

**Recommended:** exit 1 with the error on stderr.
**Chosen:** exit 1 with the error on stderr.
**Why:** a silent failure leaves a script with no patch and no sign of why, and no caller depends
on the exit code being 0 then.

### Decision 9: How is the work split?

- **One item in three phases** (command line and views, patch review, Open dialog), each
  shipping green on its own.
- **Three issues.** More overhead, and the parser that all three need would land first anyway.

**Recommended:** one item in three phases.
**Chosen:** one item in three phases.
**Why:** all three hang off one parser and one entry point, and the phases keep each step small.
