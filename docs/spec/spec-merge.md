# TortoiseGitMerge command line: behavioural spec

Read from `src/TortoiseMerge/TortoiseMerge.cpp` (`InitInstance`, `ExitInstance`), `MainFrm.cpp`
(`LoadViews`, `CheckForSave`, `FileSave`, `OnEditCreateunifieddifffile`), `AppUtils.cpp`
(`CreateUnifiedDiff`), `src/Resources/TortoiseMergeENG.rc` and
`doc/source/en/TortoiseMerge/tme_app_automation.xml` upstream. KoopaGit's parser is
`koopagit_core::mergeargs`; its differences are in `docs/divergences.md` ("Diff, merge and blame
viewers").

## 1. Switches

Keys are case-insensitive, `-` works as `/`, the first occurrence of a key wins, and an empty
value counts as absent. `CCmdLineParser` ignores every key nobody asks for.

| Switch | Effect |
|---|---|
| `/?`, `/help` | A message box with `IDS_COMMANDLINEHELP`; no window. Checked first. |
| `/groupuuid:` | Windows taskbar grouping (ignored by KoopaGit). |
| `/base:` `/basename:` `/basereflectedname:` | Base file, its title, its repository-relative name. |
| `/theirs:` `/theirsname:` `/theirsreflectedname:` | Theirs file, title, relative name. |
| `/mine:` `/minename:` `/minereflectedname:` | Mine file, title, relative name. |
| `/merged:` `/mergedname:` `/mergedreflectedname:` | Merged (target) file, title, relative name. |
| `/patchpath:` | The folder a patch applies to. |
| `/patchoriginal:` `/patchpatched:` | Words added to the titles of a patched file's two sides. |
| `/diff:` | A unified diff file. KoopaGit also reads `/patchfile:` as an alias. |
| `/oneway` | One-pane view. A `/diff:` turns it off again. |
| `/reversedpatch` | The patch is applied in reverse. |
| `/saverequired` | Closing asks to save even without edits. |
| `/saverequiredonconflicts` | Keeps `/saverequired` when the file has conflicts. |
| `/deletebasetheirsmineonclose` | Deletes base, theirs and mine on close. |
| `/wc` | With `/diff:` and no `/patchpath:`: the patch folder is the patch file's folder. |
| `/createunifieddiff` `/origfile:` `/modifiedfile:` `/outfile:` | Writes a patch and exits (§5). The key is `/outfile`, not `/outputfile`. |
| `/line:` | The line to show (1-based); below 1 is absent. |
| `/readonly` | Read-only (§3). |
| `/blame` | Blame comparison mode; also forces read-only. |
| `/resolvemsghwnd:` `/resolvemsgwparam:` `/resolvemsglparam:` | A window to notify after "Mark as resolved" (ignored by KoopaGit). |

`/title:`, `/nosvnresolve`, `/yourname:` and `/theirname:` are not read by TortoiseGitMerge.

`IDS_COMMANDLINEHELP`: "Valid command line options are:" and then one line each for
`/base:<path to base file>`, `/basename:<name to show on the view title>`,
`/theirs:<path to their file>`, `/theirsname:<name to show on the view title>`,
`/mine:<path to your file>`, `/minename:<name to show on the view title>`,
`/merged:<path to resulting merged file>`, `/mergedname:<name to show on the view title>`,
`/diff:<path to unified diff file>`, `/patchpath:<path to folder>`, `/saverequired`,
`/saverequiredonconflicts`, `/oneway <forces the one-way view>`,
`/line:<line number to jump to>`. The caption is "TortoiseGitMerge" ("KoopaGitMerge").

**Bare arguments.** Only when neither `/base` nor `/mine` is given: with 2 or 3 bare arguments,
the first is base and the second mine (both must exist, else neither is set), and the third is
theirs when it exists. With 1 bare argument, it fills "My file" of the Open dialog. KoopaGit
applies the rule only when every argument is bare; a bare argument mixed with switches is an
error.

## 2. Choosing the view

In `InitInstance`'s order: help; `/createunifieddiff`; `/diff:` with `/patchpath:` (or `/wc`)
reviews the patch against the folder, `/diff:` alone shows it; `/patchpath:` alone asks for a
patch file; base, mine and theirs give the three-way view (left theirs, right mine, bottom
merged; only the bottom is writable); base and mine give the two-way view (right writable), or
one pane with `/oneway`. When `/merged` is not given, the merged file is the mine file, so a save
writes into mine. Otherwise the Open dialog shows.

## 3. Read-only

The documentation: "Prevents the file from being edited. That means the editing capabilities of
TortoiseGitMerge are disabled." The code sets `m_bReadOnly` from the switch, from `/blame` and
from the read-only attribute of the mine file, and `m_bReadOnly` only turns off "Mark as
resolved". KoopaGit follows the documentation.

## 4. Save required and exit code

`HasUnsavedEdits()` is true when the bottom or right view has edits, or when `m_bSaveRequired` is
set, so `/saverequired` makes the close question appear without edits. At the end of
`LoadViews`, `if (m_bHasConflicts && !m_bSaveRequiredOnConflicts) m_bSaveRequired = false;`. A
save clears it.

`ExitInstance` returns 1 when `CheckResolved()` found a conflicted line in the merged view as the
window closed, else 0. `/saverequired` does not change it.

## 5. `/createunifieddiff` and "Create patch file"

`/createunifieddiff` runs before any window, and only when `/origfile` and `/modifiedfile` are
both given. Without `/outfile` a save dialog ("Save as...") asks for the file; when that is
cancelled, the normal start continues. It runs `git diff --no-index [--unified=N] -- <orig>
<modified>` into the file, with N from `TortoiseGitMerge\ContextLines` (default -1: no option).
Git exit codes 0 and 1 count as success. On the command line a failure is silent upstream.

"Create patch file" (`ID_EDIT_CREATEUNIFIEDDIFFFILE`, File menu, after "Mark as resolved") is
enabled only in the two-way view. It asks for a file (title "Save as...", filter
"Patchfiles (*.diff, *.patch)", default extension `diff`), runs the same `git diff --no-index`
on the two files on disk, and shows "Failed to create patch.\n<git's error>" on failure. When
both reflected names are known and the output starts with `diff --git ` and `index `, it rewrites
the `diff --git`, `---` and `+++` lines to `"a/<base reflected>"` and `"b/<mine reflected>"`.
