# External diff and merge tools: wait for the merge tool, trust-exit-code and block settings, clean up its temp files, honour the unified-diff viewer

Issue: #94

## Goal

Configured external tools behave as `docs/spec/spec-settings-remote.md` §1.17 and §1.18 describe:

1. An external merge tool started by `/command:conflicteditor` is waited for. After it exits, the `MergeBlockTrustBehavior` setting decides, as upstream, whether the file is marked resolved at once, the user is asked, or nothing happens.
2. The `<file>.BASE<ext>`, `<file>.LOCAL<ext>` and `<file>.REMOTE<ext>` files written next to the file are removed when the external tool exits, and when the file is marked resolved.
3. `/command:conflicteditor` on a delete/modify conflict asks upstream's question (keep the file, or delete it) instead of opening a merge tool on an empty stage.
4. The external unified-diff viewer (`DiffViewer` on the Diff Viewer page) is used by every "unified diff" action when it is set. KoopaGitUDiff stays the default.
5. The File Diff dialog passes the alternative-tool switch (Shift held) to its diff action, instead of a fixed `false`.
6. The per-extension "Advanced..." list of the Diff Viewer and Merge Tool pages stays out of this item (Decision 6).

The tool command expansion, the conflict-stage check and the after-exit decision are pure functions with unit tests.

## Upstream behaviour (TortoiseGit)

Read from `src/TortoiseProc/AppUtils.cpp` and `src/TortoiseProc/DeleteConflictDlg.cpp` on the TortoiseGit master branch.

- **`StartExtMerge`.** `blocktrust = MergeBlockTrustBehavior` (default 0). The tool is waited for only when it is external and `blocktrust >= 1`. Without the wait, the function returns right after the start, and the stage files stay. After the wait, `RemoveTempMergeFile` deletes `<file>.LOCAL<ext>`, `<file>.REMOTE<ext>` and `<file>.BASE<ext>`. Then:
  - `blocktrust == 2` and exit code 0: `git add -f -- <file>`, with no question.
  - `blocktrust == 1`: a message box with the text `IDS_MERGESUCCESSFUL` and the buttons "&Resolved" and "&No". "Resolved" runs `git add -f -- <file>`.
  - Anything else: nothing.
  - A failed `git add` shows git's output in an error box.
  - TortoiseGitMerge (the built-in tool) is never waited for. It asks about resolving on its own.
- **`ConflictEdit`.** It reads `git ls-files -u -t -z -- <file>` to learn which of the stages 1 (base), 2 (mine) and 3 (theirs) exist. When both 2 and 3 exist, it calls `StartExtMerge`. Otherwise it opens `CDeleteConflictDlg` ("Delete/modify merge conflict"). The dialog shows the file, and the state of each side: "Deleted" when that side has no stage, "Modified" when it has one and a base exists, and "Created" otherwise. Its buttons are "Modified" (or "Created" when there is no base), "Delete" and "Abort", plus "Show log" and "Show changes" per side. "Modified"/"Created" runs `git add -- <file>`. "Delete" runs `git rm -- <file>`. "Abort" does nothing. All stage files are deleted when the dialog closes.
- **`StartUnifiedDiffViewer(patchfile, title, wait, alternative)`.** It reads `DiffViewer`. The `#` rule and the alternative switch work as for `Diff`. An empty result means TortoiseGitUDiff. For an external viewer, `%1` is the patch file and `%title` the title. When the command has no `%1`, ` %1` is appended. The viewer is never waited for.
- **Error texts.** "Could not start external merge program!\n\n%s" (`IDS_ERR_EXTMERGESTART`) and "Could not start diff viewer!\n\n%s" (`IDS_ERR_DIFFVIEWSTART`).

## Design

### Pure logic in `koopagit-core`

`crates/koopagit-core/src/tools.rs` gets these functions. Each has unit tests.

- **`merge_temp_path(merged_abs, kind) -> PathBuf`**: `<merged>.<KIND><ext>` (`GetMergeTempFile`). `Repo::extract_stage` builds its path with it. So do both cleanups below.
- **`remove_merge_temp_files(merged_abs)`**: deletes the `BASE`, `LOCAL` and `REMOTE` paths from `merge_temp_path` and ignores errors (`RemoveTempMergeFile`).
- **`ConflictStages { base, mine, theirs }`** (three `bool`s) and **`parse_conflict_stages(ls_files_u_output) -> ConflictStages`**. The input is the `\0`-separated output of `git ls-files -u -z -- <path>`. Each entry is `<mode> <object> <stage>\t<path>`. The function only reads the stage numbers. `ConflictStages::is_delete_conflict()` is true when `mine` or `theirs` is missing.
- **`AfterMerge { Resolve, Ask, Leave }`** and **`after_merge(block_trust: u32, exit_ok: bool) -> AfterMerge`**: `2` with `exit_ok` gives `Resolve`. `1` gives `Ask`. Every other case gives `Leave`. This matches upstream's exact `== 1` and `== 2` tests, so a value of 3 or more gives `Leave`. `exit_ok` is true only when the tool's exit status is success. A tool killed by a signal, or a failed wait, counts as not OK.
- **`conflict_side_state(present: bool, base: bool) -> &'static str`**: "Deleted", "Modified" or "Created" (`DescribeConflictFile`).
- **`pick_udiff_viewer(settings, alternative) -> Tool`**: reads `DiffViewer` and applies the existing `resolve` (the `#` rule and the alternative switch).
- **`expand_udiff_command(template, patch, title) -> Vec<String>`**: calls `expand_command` with the variables `1` = patch and `title` = title, and the required list `["1"]`. So ` %1` is appended when the template has no `%1`.

### The conflict editor (`diffcmd::conflicteditor`)

The command reads `git ls-files -u -z -- <rel>` as today. An empty result still shows "is not in a conflicted state". Otherwise it parses the stages with `parse_conflict_stages`.

**A delete/modify conflict** (`is_delete_conflict()`). No stage file is written, and no merge tool starts. KoopaGit asks in a message box (`msgbox::ask`), titled "KoopaGit":

```
Delete/modify merge conflict
<rel>

Mine: <state of mine>
Theirs: <state of theirs>
```

Each state comes from `conflict_side_state(side present, base present)`. The buttons are "Modified" (or "Created" when there is no base stage), "Delete" and "Abort". "Abort" is the cancel button and the default. Closing the box counts as "Abort".

- "Modified" or "Created" runs `git add -- <rel>`.
- "Delete" runs `git rm -- <rel>`.
- A failed git command shows git's output with `msgbox::error`, and the command returns 1.
- "Abort" returns 1 and changes nothing.

The "Show log" and "Show changes" buttons of the upstream dialog are not offered (Decision 3).

**A conflict with both sides.** The three stages are extracted as today (`extract_stages`). The tool is picked with `pick_merge_tool`, as today.

- **The built-in tool** (KoopaGitMerge) starts detached as today, with `/deletebasetheirsmineonclose`. It deletes the stage files and asks "Mark as resolved" itself, so nothing changes here.
- **An external tool.** The command line is expanded as today. Then:
  1. The child is started with `std::process::Command::spawn`. On failure, KoopaGit shows "Could not start external merge program!\n\n<program>\n\n<error>" with `msgbox::error`, removes the stage files with `remove_merge_temp_files`, and returns 1.
  2. The child is handed to `koopagit_core::process::reap`, and the command joins the returned thread to get the exit status. The `conflicteditor` process shows no window while it waits, so nothing freezes. Every caller (the shell menu and the file-list action "Edit conflicts") starts `conflicteditor` as its own process, so the caller never waits (Decision 1).
  3. When the tool exits, `remove_merge_temp_files` deletes the stage files. This happens for every value of `MergeBlockTrustBehavior`.
  4. `after_merge(settings.dword("MergeBlockTrustBehavior", 0), exit_ok)` decides:
     - `Resolve`: run `git add -f -- <rel>` (the command `koopagit_core::fileops::resolve` builds).
     - `Ask`: a message box titled "KoopaGit" with the text "Was the merge of\n<rel>\nsuccessful?" and the buttons "&Resolved" and "&No" ("&No" is the default). "&Resolved" runs the same `git add -f`.
     - `Leave`: nothing.
     A failed `git add` shows git's output with `msgbox::error` and returns 1. Otherwise the command returns 0.

When `extract_stages` fails, the command shows the error as today, and `extract_stages` has already removed the files it wrote.

### Cleanup when a file is marked resolved

- `fileops::remove_merge_temp_files` in `crates/koopagit-dialogs/src/fileops.rs` (used by `/command:resolve`) also removes the three `merge_temp_path` files of each path. Today it only removes `<file>.BASE` without the extension, so it misses the files KoopaGit writes. It keeps removing the `.BASE`, `.LOCAL`, `.REMOTE`, `.BACKUP` and `.orig` names it removes today.
- The file-list actions "Resolve", "Resolve using theirs" and "Resolve using mine" (`filelist_actions.rs`, `A::ResolveConflict`, `A::ResolveTheirs`, `A::ResolveMine`) remove the `merge_temp_path` files of each path after their job succeeds, as `/command:resolve` does.

### The unified-diff viewer

`crates/koopagit-dialogs/src/diffcmd.rs` gets two functions. Every unified-diff action uses one of them.

- **`start_unified_file(settings, patch, title, alternative)`** for a patch that is already a file. With `pick_udiff_viewer` giving `Tool::External(cmd)`, it starts `expand_udiff_command(cmd, patch, title)` detached. Otherwise it starts `koopagit-merge /diff:<patch>` detached, as the callers do today. A start failure shows "Could not start diff viewer!\n\n<program>\n\n<error>".
- **`show_unified_text(settings, title, text, alternative)`** for diff text made in the process. With an external viewer, it writes the text to a new temp file (`tempfiles::new_file("<name>", ".diff")`, where `<name>` is the file name of the diffed path, or `diff` for a whole revision) and calls `start_unified_file`. Without one, it shows the text in-process with `viewers::run_udiff`, as today.

The callers:

| Where | Today | After |
|---|---|---|
| `diffcmd::diff` with `/unified` (three places) | `viewers::run_udiff` | `show_unified_text`, alternative = `/alternative` |
| `diffcmd::prevdiff` with `/unified` | `viewers::run_udiff` | `show_unified_text`, alternative = `/alternative` |
| `diffcmd::showcompare` with `/unified` | `viewers::run_udiff` | `show_unified_text`, alternative = `/alternative` |
| `logactions::show_patch_text` (combined diffs of a merge, from the Log and the Reflog) | `koopagit-merge /diff:` | `start_unified_file`, alternative = false, title = the short commit id |
| Apply Patches "View patch" (`applypatch.rs`, `on_view_patch`) | `koopagit-merge /diff:` | `start_unified_file`, alternative = false, title = the patch file name |
| Send Mail patch preview (`sendmail.rs`, `preview_args`) | `koopagit-merge /diff:` | `start_unified_file`, alternative = false, title = the patch file name |

Where a caller has no `Settings` value at hand, it uses `Settings::load_default()`. `DiffViewer` is a KoopaGit setting, not a git config key.

These stay as they are: `merge_app`'s own `/diff:` handling (it is the built-in viewer itself), Apply Patches "Review patch" and the shell's "Apply patch" (they open KoopaGitMerge for a patch review, not the viewer).

### The alternative switch in the File Diff dialog

`filediff::do_diff` gets an `alternative: bool` argument and passes it to `start_diff`.

- The File Diff list passes "Shift is held" for a double-click on a row and for Enter. The shared `FileList` component in `crates/koopagit-ui/ui/common.slint` reports Shift with an activation: the `activated` callback gets a second `bool` argument, and so does the `FileListBridge.activate` call. For a double-click, the value is the Shift state of the pointer press that ended the double-click. For Enter, it is the Shift state of the key event. Every other user of `FileList` takes the argument and ignores it.
- The File Diff context menu "Compare" passes `false`. Slint menu items report no modifier keys.
- The Log's changed-files list (`log.rs`, the call to `do_diff`) passes `false`. It does not use `FileList`, and the Log is not part of this item.

### Divergences

`docs/divergences.md` gets these rows, in the Diff, merge and blame viewers table:

- **External merge tool wait.** TortoiseGit waits for an external merge tool only when "Block TortoiseGit while executing the external merge tool" is on, and then the calling dialog is blocked. Without it, the `.BASE`/`.LOCAL`/`.REMOTE` files stay in the working tree. KoopaGit always waits, in the separate `conflicteditor` process, so the calling dialog is never blocked. It always removes the three files when the tool exits. The block and trust settings only decide what happens after the exit. Reason: the launcher runs each command in its own process, and the issue asks that the files never stay behind.
- **Delete/modify conflict.** TortoiseGit shows a "Delete/modify merge conflict" dialog with "Show log" and "Show changes" buttons per side. KoopaGit asks the same question in a message box with the same states and the "Modified"/"Created", "Delete" and "Abort" buttons, without "Show log" and "Show changes". Reason: a smaller first implementation. The Log and Diff are still available from the file lists.

The row "Diff Viewer | Per-extension "Advanced..." dialog" stays as it is.

### Tests

In `koopagit-core` (`tools.rs`):

- `merge_temp_path` for `a.txt` gives `a.txt.BASE.txt`, and for a file without an extension `Makefile.LOCAL`. `extract_stage` still writes to that path (the existing test `missing_conflict_stage_gives_an_empty_file` keeps passing).
- `parse_conflict_stages` on a modify/modify entry list (stages 1, 2, 3), an add/add list (2, 3), a "deleted by them" list (1, 2), a "deleted by us" list (1, 3), and an empty string. `is_delete_conflict` is true for the two delete cases only.
- A real delete/modify conflict in a fixture repository (one branch deletes `a.txt`, the other changes it) gives stages 1 and 2 (or 1 and 3) from `git ls-files -u -z`.
- `after_merge` for each block-trust value 0 to 3, with `exit_ok` true and false.
- `conflict_side_state` for the three cases.
- `pick_udiff_viewer`: empty gives `Internal`. `#less` gives `Internal`, and `External("less")` with `alternative`. `less` gives `External("less")`, and `Internal` with `alternative`.
- `expand_udiff_command`: `viewer --title "%title" %1` expands both placeholders and keeps the quoted title as one argument. `viewer` gets the patch path appended.
- `remove_merge_temp_files` removes the three files and leaves the merged file itself.

In `koopagit-dialogs`:

- `fileops::remove_merge_temp_files` removes `a.txt.BASE.txt`, `a.txt.LOCAL.txt` and `a.txt.REMOTE.txt` and leaves `a.txt`.
- The external-merge flow is split so that the part after the exit (remove the files, decide, run `git add -f`) is a function that takes the exit status and the answer to the question. A test runs it on a fixture conflict with block-trust 2 and a success status, and checks that the file is no longer unmerged and the three stage files are gone. A second test with block-trust 0 checks that the file is still unmerged and the stage files are gone.
- The delete/modify flow is split the same way: a function takes the chosen button. In a fixture with a delete/modify conflict, "Delete" leaves the path deleted and resolved, "Modified" leaves it present and resolved, and "Abort" leaves it unmerged.

## To-dos

None.

## Decisions

### Decision 1: Where does KoopaGit wait for the external merge tool, and when?

- **Always, in the `conflicteditor` process.** The process has no window, so nothing freezes. The caller is another process and never blocks. The stage files can be removed for every setting value.
- **Only when "Block" is on, like upstream.** The stage files stay in the working tree when "Block" is off, which is what the issue asks to fix.
- **On a background thread inside the calling dialog.** Callers start `conflicteditor` as a separate process today. Moving the merge flow into each dialog would change every caller.

**Recommended:** always, in the `conflicteditor` process.
**Chosen:** always, in the `conflicteditor` process.
**Why:** the launcher already isolates the command in its own process, so waiting costs the user nothing. It is the only option that removes the stage files for every setting value, and the after-exit decision still follows upstream exactly.

### Decision 2: What does KoopaGit do after the external merge tool exits?

- **Upstream's rule.** Value 2 and exit code 0: mark resolved. Value 1: ask "Was the merge of <file> successful?" with "Resolved" and "No". Anything else: nothing.
- **Also ask at value 2 when the exit code is not 0.** Friendlier, but upstream does not do it.

**Recommended:** upstream's rule.
**Chosen:** upstream's rule.
**Why:** TortoiseGit is the spec. The question text is upstream's `IDS_MERGESUCCESSFUL`.

### Decision 3: How is the delete/modify question asked?

- **A message box with the side states and the "Modified"/"Created", "Delete" and "Abort" buttons.** It uses the existing `msgbox::ask`.
- **A new Slint dialog like `CDeleteConflictDlg`, with "Show log" and "Show changes" per side.** Closer to upstream, at the cost of a new window, its keyboard handling and its tests.

**Recommended:** a message box.
**Chosen:** a message box.
**Why:** the question, the states and the outcomes match upstream. The two extra buttons only open other views that the file lists already offer. The divergence is recorded.

### Decision 4: Which actions use the external unified-diff viewer?

- **Every action that shows a patch in KoopaGitUDiff:** `/unified` on diff, prevdiff and showcompare; combined merge diffs; Apply Patches "View patch"; the Send Mail preview.
- **Only the `/unified` launcher commands.**

**Recommended:** every action that shows a patch in KoopaGitUDiff.
**Chosen:** every action that shows a patch in KoopaGitUDiff.
**Why:** upstream sends all of these through `StartUnifiedDiffViewer`, and the issue asks for "every unified diff action". KoopaGitMerge's own `/diff:` and the patch review stay with KoopaGitMerge, as upstream sends them to TortoiseGitMerge.

### Decision 5: How does the File Diff dialog learn that Shift is held?

- **The shared `FileList` component reports Shift with each activation (double-click and Enter).** Other lists ignore it.
- **Remember the Shift state of the last pointer press in the Rust selection code.** It misses Enter, and it couples two unrelated events.
- **Keep `false`.** It leaves goal 5 undone.

**Recommended:** `FileList` reports Shift with each activation.
**Chosen:** `FileList` reports Shift with each activation.
**Why:** it is the one place both a double-click and Enter pass through, and it matches upstream's "Shift held at the time of the diff". The context menu stays at `false`, since Slint menus carry no modifiers.

### Decision 6: Does the per-extension "Advanced..." list come with this item?

- **No. It stays a recorded divergence for a later item.** The settings are already honoured when set by hand.
- **Yes.** It needs a new dialog with a list and Add, Edit and Remove, plus a way to list every `DiffTools\` and `MergeTools\` key in the settings store.

**Recommended:** no.
**Chosen:** no.
**Why:** it is a separate window with its own storage work. The rest of this item already spans the core, the launcher, the dialogs and a shared UI component. A person can file it as its own issue.
