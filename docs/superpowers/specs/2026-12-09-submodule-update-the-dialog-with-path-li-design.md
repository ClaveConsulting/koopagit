# Submodule Update: the dialog with path list and options, instead of a fixed command

Issue: #85

## Goal

`/command:subupdate` opens TortoiseGit's Submodule Update dialog. The user picks submodule paths
and options, and OK runs `git submodule update` with the command line TortoiseGit builds, in the
progress dialog. Today `crates/koopagit-dialogs/src/misc.rs:43-47` runs a fixed
`git submodule update --init --recursive` and ignores `/bkpath:` and `/selectedpath:`.

`/command:subsync` is checked against upstream the same way, and its command line changes to match.

The command lines and the path rules live in `koopagit-core`, with unit tests. The upstream
behaviour is written down in `docs/spec/spec-dialogs-2.md`.

Upstream sources read for this spec (gitlab.com/tortoisegit/tortoisegit, `master`):

- `src/TortoiseProc/SubmoduleUpdateDlg.cpp` and `.h`
- `src/TortoiseProc/Commands/SubmoduleCommand.cpp` (`SubmoduleUpdateCommand`,
  `SubmoduleSyncCommand`)
- `src/Resources/TortoiseProcENG.rc:1892-1913` (`IDD_SUBMODULE_UPDATE`) and `:4047`
  (`IDS_ERR_NOTFOUND_SUPER_PRJECT`)
- `src/Git/GitAdminDir.cpp:31-53` (`GetSuperProjectRoot`)
- `src/Git/MassiveGitTaskBase.cpp:209-234` (`ConvertToCmdList`)

## Behaviour after the change

### Which repository the commands act on (both commands)

1. **The start folder.** It is `/bkpath:` when given. Otherwise it is the parent folder of the
   first `/path:` (upstream cuts the first path at its last separator, even when that path is a
   folder). With neither, it is the working tree the launcher found.
2. **The superproject root.** Starting at the start folder and walking up, the first folder that
   holds a `.git` entry (folder or file) is the candidate. It is the superproject root when it also
   holds a `.gitmodules` file. When it has no `.gitmodules`, or no folder up to the file-system root
   has `.git`, the command shows the error "Could not find Super-project" (caption "KoopaGit") and
   exits with failure. No dialog opens.
3. **The launcher probes `/bkpath:`.** When a command has no `/path:` but has `/bkpath:`, the
   launcher looks for the repository from `/bkpath:` before the current directory. Today every
   caller that passes only `/bkpath:` (Pull, Switch, Reset, New Worktree, the log, the repository
   browser) depends on the current directory.
4. **The path filter.** Each `/path:` that is a folder becomes a path relative to the superproject
   root, with `/` separators. The root itself (an empty relative path) and a folder outside the
   superproject are dropped. Paths that are files are dropped.

### The Submodule Update dialog (`/command:subupdate`)

**Layout** (`IDD_SUBMODULE_UPDATE`, caption "Submodule Update", resizable):

- Top: the label `Path:` and, to its right, the list of submodule paths. Each path is a row with a
  check box. The list grows with the window.
- Below it, the group box `Submodule Update Options`, in two columns:
  - Left: `Initialize submodules (--init)`, `Recursive`, `Force`, `Remote tracking branch`.
  - Right: `No fetch`, `Merge`, `Rebase`.
- Bottom left: `Select/deselect all` (a three-state check box), and under it `Whole Project`.
- Bottom right: `OK` (the default button) and `Cancel`. There is no Help button, as in Submodule
  Add.
- Access keys, from the template's `&` marks: Alt+A Select/deselect all, Alt+W Whole Project,
  Alt+I Initialize submodules, Alt+R Recursive, Alt+F Force, Alt+N No fetch, Alt+M Merge,
  Alt+B Rebase, Alt+T Remote tracking branch. Enter is OK and Escape is Cancel.
- The window's size and position are remembered under the name `SubmoduleUpdateDlg`
  (`TortoiseProc\ResizableState\SubmoduleUpdateDlg`).

**Window title.** `<root>` is the superproject root. When `Whole Project` is unchecked and the path
filter is not empty, the title path is `<root>` joined with the first filter path, and `, ...` is
added when the filter has more than one path. Otherwise the title path is `<root>`. The title is
built with the existing `window_title(path, "Submodule Update")`, so it ends in
`- Submodule Update - KoopaGit`. It is rebuilt when `Whole Project` changes.

**The path list.**

- It lists the superproject's submodules. A submodule is every path that is a gitlink in the index
  (mode `160000`) or is named by a `submodule.<name>.path` entry in the working tree's
  `.gitmodules`. Each path is listed once.
- With `Whole Project` checked, or with an empty path filter, every submodule is listed. Otherwise a
  submodule is listed when its path starts with `<filter path>/` for some filter path. A submodule
  folder that is itself in the filter does not match its own path, as in upstream.
- The list is sorted in natural order, ignoring case: runs of digits compare by their number, so
  `lib2` comes before `lib10` (upstream's `StrCmpLogicalW`).
- When reading the submodules fails, a message box shows "Could not get submodule list." with the
  error, and the list is empty.

**Which rows are checked when the list fills.**

- The wanted paths are the `/selectedpath:` value (with `\` replaced by `/`) when given. Otherwise
  they are the stored selection: the value of `History\SubmoduleUpdatePath\<WD>`, split at `|`,
  with empty parts dropped.
- With no wanted paths, every row is checked. Otherwise exactly the rows whose path equals a wanted
  path are checked. A stored selection that matches no row leaves every row unchecked.
- The list fills when the dialog opens and again each time `Whole Project` changes. A refill
  starts again from the wanted paths, so check marks the user changed by hand are lost. This is
  upstream's behaviour.

**Select/deselect all and OK.**

- After each change to the list, `Select/deselect all` shows: unchecked when no row is checked,
  checked when every row is checked, and the third (mixed) state otherwise. OK is enabled only
  when at least one row is checked. An empty list therefore disables OK.
- Clicking `Select/deselect all` when it is unchecked checks every row. Clicking it when it is
  checked or mixed unchecks every row. (Upstream's three-state box moves from checked to mixed,
  and then forces mixed to unchecked.)

**Whole Project.**

- It is enabled only when the path filter is not empty.
- Its state is read from `TortoiseProc\ShowWholeProject\<WD>` (default 0). This is the same key
  the Commit dialog uses. Each change is written to that key and saved at once, then the title is
  rebuilt and the list refills.

**Options and their stored state.** There is no mutual exclusion between any options: every
option is a plain check box, as in upstream (see Decision 1). Each option is read when the dialog
opens from `TortoiseProc\SubmoduleUpdate\<WD>\<name>`:

| Option | Key name | Default |
|---|---|---|
| Initialize submodules (--init) | `init` | 1 |
| Recursive | `recursive` | 0 |
| Force | `force` | 0 |
| No fetch | `nofetch` | 0 |
| Merge | `merge` | 0 |
| Rebase | `rebase` | 0 |
| Remote tracking branch | `remote` | 0 |

`<WD>` is the superproject root with `:` replaced by `_` (the existing `workdir_key`).

**OK.** It writes all seven option keys, and writes the checked paths, joined with `|`, to
`History\SubmoduleUpdatePath\<WD>`. It saves the settings, closes the dialog, and runs the
commands below in the progress dialog in the superproject root. Cancel and closing the window
write nothing more (a `Whole Project` change is already saved) and exit with failure.

### The Submodule Update command line

The arguments, in this order, each only when its option is checked:

```
submodule update --progress [--init] [--recursive] [--force] [--no-fetch] [--merge] [--rebase] [--remote]
```

`--progress` is always there.

- **Every row checked:** one command with no paths.
- **Some rows checked:** the arguments above, then `--`, then the checked paths in list order.
  When the paths do not fit in one command line, they are split over several commands, each
  starting with the whole prefix including `--`. The split uses the existing
  `koopagit_core::git_cli::chunk_args` (KoopaGit's form of upstream's `ConvertToCmdList`).

When Merge and Rebase are both checked, both flags are passed. Git then uses the last one, so the
update rebases.

The progress dialog's title is `window_title(<root>, "Submodule Update")`. Its auto-close follows
`/closeonend:` and then `AutoCloseGitProgress`, as today.

**Buttons after the run.** Only after a run that succeeded, and only when a bisect is in progress
in the superproject (its git folder holds `BISECT_START`), the progress dialog offers four buttons:
`Bisect good`, `Bisect bad`, `Bisect skip` and `Bisect reset`. They launch `/command:bisect` with
`/good`, `/bad`, `/skip` or `/reset` on the superproject root. These are the captions of the same
entries in KoopaGit's context menu. There are no other buttons.

### Submodule Sync (`/command:subsync`)

Upstream opens no dialog. It runs, in the superproject root, one command for each `/path:` that is
a folder:

- the folder is the superproject root: `git submodule sync`
- any other folder: `git submodule sync -- <folder relative to the root>`

There is no `--recursive`, so today's `git submodule sync --recursive` changes to this. When no
`/path:` is a folder, KoopaGit runs `git submodule sync` once for the whole superproject (see
Decision 6). The progress title is `window_title(<root>, "Submodule Sync")`, with no buttons after
the run.

The Sync dialog's own Submodule button (`git submodule sync --recursive`, spec-settings-remote
§2.4) is a different upstream code path and does not change.

## Design

### Core: `crates/koopagit-core/src/submodule.rs` (new module)

All logic that does not need a window lives here, and has unit tests:

- `superproject_root(start: &Path) -> Option<PathBuf>`: rule 2 above. Both commands then open the
  repository at that root (`Repo::discover`) and run there, even when the launcher found a
  different one (for example a submodule).
- `start_folder(bkpath: Option<&Path>, first_path: Option<&Path>, fallback: &Path) -> PathBuf`:
  rule 1 above.
- `path_filter(root: &Path, paths: &[PathBuf]) -> Vec<String>`: rule 4 above.
- `list(repo: &Repo, filter: &[String]) -> Result<Vec<String>>`: the submodule paths, filtered,
  without duplicates, sorted. It reads the index's gitlink entries and the `.gitmodules` file with
  `gix` (a read-only query, so no `git` process).
- `natural_cmp(a: &str, b: &str) -> Ordering`: the sort order above.
- `wanted_paths(selected_path: Option<&str>, stored: &str) -> Vec<String>` and
  `initially_checked(list: &[String], wanted: &[String]) -> Vec<bool>`: the preselection rules.
- `UpdateOptions { init, recursive, force, no_fetch, merge, rebase, remote }` with
  `Default` giving upstream's defaults, and `update_commands(&UpdateOptions, checked: &[String],
  all_checked: bool) -> Vec<Vec<String>>`: the command line rules, using `chunk_args`.
- `sync_commands(filter_with_root: &[String]) -> Vec<Vec<String>>`: the Sync rules. An empty
  string in its input stands for the root.
- The settings key builders for the option keys, the stored selection and the Whole Project key.

`koopagit-core/src/lib.rs` exports the module.

### Launcher: `crates/koopagit-proc/src/main.rs`

When the invocation has no `/path:` and has `/bkpath:`, the repository probe uses `/bkpath:`
before the current directory. `Context.paths` stays empty in that case.

### Dialog: `crates/koopagit-dialogs/src/subupdate.rs` (new) and `crates/koopagit-ui/ui/subupdate.slint` (new)

- `subupdate::run(ctx)` replaces `misc::subupdate`, and `subupdate::sync(ctx)` replaces
  `misc::subsync`. `main.rs` dispatches to them. `misc.rs` keeps the other commands.
- The Slint component `SubmoduleUpdateDialog` follows `SubmoduleAddDialog` and
  `DeleteRemoteTagDialog`: a `KoopaWindow` with `DialogKeys`, `CheckBox` rows in a `ListView` for
  the paths, and the existing `TriCheck` for `Select/deselect all`. It is exported through
  `dialogs.slint` and `koopagit-ui`.
- The select-all state, the OK state and the click rules are small pure functions in
  `subupdate.rs`, tested there. The Slint file only shows their results.
- `window::names` gains `SUBMODULE_UPDATE = "SubmoduleUpdateDlg"`.
- The bisect buttons use `PostAction::on_success`.

### Tests

Core (`submodule.rs`), all without a window:

- `update_commands`: defaults alone (`--progress --init`); each option alone; all seven options in
  the fixed order; every row checked gives no `--` and no paths; some rows checked gives `--` and
  the paths in order; a path list longer than one command line is split, and each command starts
  with the full prefix and `--`.
- `sync_commands`: the root alone; one folder; the root and a folder; an empty input.
- `superproject_root`: a folder inside a superproject with `.gitmodules`; a `.git` file (a
  submodule or linked worktree) with and without `.gitmodules`; a repository without
  `.gitmodules`; no repository at all.
- `start_folder` and `path_filter`: `/bkpath:` wins; the parent of the first path; files, the root
  and outside folders are dropped; `\` separators on Windows become `/`.
- `list`: a temporary repository with gitlinks in the index and paths in `.gitmodules` (one in
  both, one only in each); the filter prefix rule, including that a filter equal to a submodule's
  own path does not list it; two filters that both contain a path list it once; natural order.
- `natural_cmp`: `lib2` before `lib10`, case ignored, equal digits with leading zeros.
- `wanted_paths` and `initially_checked`: `/selectedpath:` with `\`; the stored value with empty
  parts; no wanted paths checks every row; a stored value that matches nothing checks no row.

Dialogs (`subupdate.rs`): the select-all state for none, some and all rows checked; a click from
each state; OK disabled for an empty list and for no checked row.

Launcher: a `/bkpath:`-only invocation finds the repository at `/bkpath:` when the current
directory is outside any repository.

### Documentation

- `docs/spec/spec-dialogs-2.md`: a new section "9. Submodule Update (`/command:subupdate`) and
  Submodule Sync (`/command:subsync`)" with the upstream behaviour in this spec's "Behaviour after
  the change": the layout and captions with RC line numbers, the settings keys and defaults, the
  preselection and Whole Project rules, the command lines, the post buttons, the superproject
  lookup and the error text, and the Sync command lines. Upstream file and line citations as in the
  other sections.
- `docs/divergences.md`, table "Additional dialogs": one row each for the path list shown as check
  box rows (upstream: a multi-select list box), a submodule listed once when two selected folders
  contain it (upstream lists it twice), the submodule list read from the index and `.gitmodules`
  (upstream's libgit2 also counts `HEAD` and `.git/config` entries), the natural sort without the
  `NoStrCmpLogical` policy, and Submodule Sync with no selected folder running one command for the
  whole superproject (upstream runs nothing).

## Out of scope

- The Sync dialog's Submodule button and its `--recursive` command lines.
- The Commit dialog's use of `ShowWholeProject`.
- Submodule Add.

## To-dos

None.

## Decisions

### Decision 1: Do Merge and Rebase (or any other options) exclude each other?

- **No exclusions, as in upstream.** Every option is a plain check box. With Merge and Rebase both
  checked, both flags are passed and git uses the last one (`--rebase`).
- **Merge and Rebase exclude each other.** Checking one unchecks the other, as the issue expected.

**Recommended:** no exclusions, as in upstream.
**Chosen:** no exclusions, as in upstream.
**Why:** the issue asks for "upstream's mutual exclusions", but upstream has none.
`SubmoduleUpdateDlg.cpp` binds each option with `DDX_Check` and handles no option click, and the
template declares every option `BS_AUTOCHECKBOX`. Parity is the rule, and git already settles the
conflict.

### Decision 2: How does the path list look?

- **A row with a check box per path.** Clicking a row toggles it, like upstream's
  `LBS_MULTIPLESEL` list box. This is the pattern the Delete Remote Tags dialog already uses.
- **A list box with multi-selection.** Each click toggles the row's highlight, with no check box.

**Recommended:** a row with a check box per path.
**Chosen:** a row with a check box per path.
**Why:** the behaviour is the same, the issue asks for check boxes, and KoopaGit already has the
widget. A highlight-only toggle list is a custom widget in Slint, and a highlight is easy to read
as focus. The difference is recorded in `docs/divergences.md`.

### Decision 3: How is the superproject root found?

- **A core function that follows `GetSuperProjectRoot`, and the launcher probes `/bkpath:`.** The
  root is the nearest folder with `.git`, and it must hold `.gitmodules`.
- **Use the repository the launcher already found.** No error for a repository without
  `.gitmodules`, and `/bkpath:` keeps being ignored.

**Recommended:** a core function that follows `GetSuperProjectRoot`, and the launcher probes
`/bkpath:`.
**Chosen:** a core function that follows `GetSuperProjectRoot`, and the launcher probes
`/bkpath:`.
**Why:** the issue names the ignored `/bkpath:` as a defect. Six callers pass only `/bkpath:` and
would otherwise depend on the current directory. Upstream's error for a repository without
`.gitmodules` is part of the behaviour to clone.

### Decision 4: How does KoopaGit read the list of submodules?

- **With `gix`: gitlinks in the index and paths in `.gitmodules`.** A read-only query, no process.
- **With `git submodule status` or `git ls-files --stage`.** A `git` process and output parsing.

**Recommended:** with `gix`.
**Chosen:** with `gix`.
**Why:** the settled backend split uses `gix` for fast read-only queries. Index plus `.gitmodules`
covers every submodule a user can update. Upstream's libgit2 also counts a path found only in
`HEAD` or `.git/config`, and `git submodule update` skips such a path anyway. The difference is
recorded in `docs/divergences.md`.

### Decision 5: Is a submodule listed twice when two selected folders contain it?

- **Once.** The list has no duplicates.
- **Twice, as in upstream.** Upstream adds the path once for each matching filter folder.

**Recommended:** once.
**Chosen:** once.
**Why:** a duplicate row is an upstream slip with no use. Two rows for one path would also pass the
path twice to git when checked. The difference is recorded in `docs/divergences.md`.

### Decision 6: What does Submodule Sync run when no selected path is a folder?

- **One `git submodule sync` for the whole superproject.**
- **Nothing, as in upstream.** The progress dialog opens with no command.

**Recommended:** one `git submodule sync` for the whole superproject.
**Chosen:** one `git submodule sync` for the whole superproject.
**Why:** the callers that pass only `/bkpath:` would otherwise get an empty progress window. The
context menu passes folders, so the menu path keeps upstream's exact command lines. The difference
is recorded in `docs/divergences.md`.

### Decision 7: Where do the command builders and path rules live?

- **A new `koopagit-core` module, `submodule.rs`.** The dialog only wires state to the window.
- **In the dialog crate, next to the window code.**

**Recommended:** a new `koopagit-core` module.
**Chosen:** a new `koopagit-core` module.
**Why:** the issue asks for the builder in `koopagit-core` with unit tests. The architecture rule
keeps git logic free of GUI code. The Sync dialog's Submodule button can reuse it later.
