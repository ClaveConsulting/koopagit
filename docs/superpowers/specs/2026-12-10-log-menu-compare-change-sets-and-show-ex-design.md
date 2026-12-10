# Log menu: "Compare change sets", "Show extra changes after merge", "Revert changes by these commits", Sync's "Search log messages" and the message-pane menu

Issue: #91

## Goal

Five Log menu entries do what TortoiseGit does (`docs/spec/spec-menus.md` §2.3, §3.3 and §5):

1. **"Comp&are change sets"** makes a patch of each of the two selected commits with
   `git format-patch --stdout X~1..X` and opens the two patch files in the diff tool. Today it
   does the same as "Compare revisions".
2. **"Unified diff with" a merge** runs upstream's three commands. "Show extra changes after
   merge" runs `git diff-tree --cc <E>`. "Only Merged Files" runs a `-c` combined diff. Today both
   run the same `diff-tree -p --cc` command.
3. **"Revert change(s) by this/these commit(s)"** collects the message of every commit it
   reverted into `MERGE_MSG`, uses upstream's texts and `-m` rule, and ends with upstream's
   "OK / Commit" box.
4. **Sync's In/Out Commits lists** no longer show "Search &log messages...". It does nothing there
   today.
5. **The Log's message pane** shows its menu only when exactly one commit row is selected.

Each fixed action has a unit test on the `git` command line it builds, or on the rule it applies.

Out of scope:

- The path filter and "follow renames" for "Unified diff with" a merge. The merge sub-entries pass
  no path, like the "Parent n" sub-entries next to them today.
- Shift for the alternative diff tool. No Log action detects Shift today (see the "Shift-held menu
  variants" row in `docs/divergences.md`).
- The RefLog dialog's own Revert entry (`reflog.rs`, `menus/reflog.rs`). It has its own code and
  is not the log list's menu.
- A Find dialog. KoopaGit has none (see the "Log Ctrl+F / F3" row in `docs/divergences.md`).

Upstream references are to `src/TortoiseProc/GitLogListAction.cpp` (LLA),
`src/Git/Git.cpp` and `src/TortoiseProc/LogDlg.cpp` at TortoiseGit `master`, read on
2026-12-10. The KoopaGit code sits in `crates/koopagit-dialogs/src/logactions.rs` (`run`,
`revert`, `show_combined_diff`, `show_patch_text`), `menus/log.rs` (`LogMask::sync`), `sync.rs`
(the `LogActions` it builds), `log.rs` (`on_message_menu`) and `crates/koopagit-ui/ui/log.slint`
(the message pane's `DynMenuArea`).

## Part 1: Compare change sets

Upstream (LLA:429-452): two temporary files, `git format-patch --stdout <X>~1..<X>` into each, for
the first selected row (the top one) and the last selected row. Then `StartExtDiff(patch1,
patch2, ...)`: the first row's patch is the left (base) side, the last row's is the right side.
The two names shown are the two full hashes.

KoopaGit:

- `LogAction::CompareTwoCommitChanges` gets its own arm in `LogActions::run`. It no longer shares
  the `CompareTwo` arm.
- A pure function `pub fn change_set_patch_args(id: &str) -> Vec<String>` returns
  `["format-patch", "--stdout", "<id>~1..<id>"]`.
- The arm takes `sel[0]` (first) and `sel[sel.len() - 1]` (last). On `crate::worker::background`
  it runs `Git::new(&workdir).run(change_set_patch_args(id))` for the first, then for the last.
  It writes each output to `koopagit_core::tempfiles::new_file(<first 8 chars of id>, ".patch")`.
  The `.patch` extension lets the diff-tool choice by extension work as upstream's
  `<hash>.patch` names do.
- In `done`, on the UI thread, it calls `crate::diffcmd::start_diff(&Settings::load_default(),
  first_patch, last_patch, <first full id>, <last full id>, false, None)`.
- When `git` fails for a commit, nothing opens. An error box (`confirm`, title "KoopaGit", button
  "OK") says `Could not generate patch for commit <full id>.` and then, on a new line, git's
  error text. When the first commit fails, the second is not run. This is upstream's text.
- A root commit has no `~1`, so its patch fails with git's error, as upstream. The working-tree
  row has an empty id, so the command is `~1..` and fails the same way, as upstream.
- When a temporary file cannot be made, the box says `Could not create temp file.`, as upstream.

## Part 2: "Unified diff with" a merge

Upstream (LLA:187-274, `Git.cpp` `GetUnifiedDiffCmd`):

| Sub-entry | `k` | Command |
|---|---|---|
| All Parents | `ALL_PARENTS` (0xFFFF) | `git diff-tree -r -p -m [--unified=<n>] --stat --end-of-options <E> --` |
| Only Merged Files | `ONLY_MERGED` (0xFFFE) | `git diff-tree -r -p -c [--unified=<n>] --stat --end-of-options <E> --` |
| Show extra changes after merge | `EXTRA_AFTER_MERGE` (0xFFFD) | `git diff-tree --cc <E>` |

`--unified=<n>` is added when the `diff.context` config value is an integer of 0 or more.
`git diff-tree` is a plumbing command and does not read `diff.context` itself, so upstream passes
it.

For "Show extra changes after merge", upstream reads the output. When the first line is not the
commit's full hash, or the second line is missing or empty, it shows the box "No extra changes
after merge" (button OK). Otherwise it opens the output in the unified-diff viewer. A clean merge
prints only the hash line, so it gets the box.

KoopaGit:

- A pure function `pub fn merge_diff_args(id: &str, k: u32, context: Option<u32>) -> Vec<String>`
  builds the three command lines of the table. `context` is placed as `--unified=<n>` right after
  `-m` or `-c`. It is ignored for `EXTRA_AFTER_MERGE`.
- A pure function `pub fn has_extra_changes(id: &str, output: &str) -> bool` applies the rule
  above: the first line equals `id`, and a second line exists and is not empty.
- `show_combined_diff` keeps its signature (the RefLog dialog also calls it). Its background job
  first reads `diff.context` with `git config --type=int --get diff.context`. A missing or
  invalid value, or a negative one, gives `None`. Then it runs `merge_diff_args`.
- When `git diff-tree` fails, the job no longer treats the failure as empty output. `done` shows
  an error box with git's error text (title "KoopaGit", button "OK"), and opens no viewer.
- For `EXTRA_AFTER_MERGE`, `done` shows the box "No extra changes after merge" (title "KoopaGit",
  button "OK") when `has_extra_changes` is false. This text replaces "There are no changes after
  the merge.".
- Otherwise the output opens in the unified-diff viewer through `show_patch_text`, as today.

## Part 3: Revert changes by these commits

Upstream (LLA:50-117 `RevertSelectedCommits`, LLA:1119-1147 `ID_REVERTREV`, `Git.cpp`
`GitRevert` and `LoadTextFile`):

1. A box "Revert the selected commit(s)?" with Yes and No. No is the default.
2. For each selected row from top to bottom, the working-tree row skipped:
   `git revert --no-edit --no-commit [-m <parent>] <hash>`. `parent` is the "Parent n" sub-entry
   when exactly one row is selected, and 0 otherwise. `-m` is passed only when `parent` is 1 or
   more. So a merge commit inside a selection of several fails with git's error, as upstream.
3. After each successful revert, git has written that commit's revert message to `MERGE_MSG`.
   Each `git revert --no-commit` overwrites the file, so upstream collects the messages itself.
   It appends the file's text to its own text, with a newline between them. It then turns every
   `\r\n` into `\n`, trims the trailing newlines and adds one `\n`. The result is each message,
   trimmed, separated by one blank line, ending with one newline. This applies to every reverted
   commit, merge or not.
4. When a revert fails:
   - With one row selected: an error box, the text "Failed revert" then git's error, button OK.
     The loop ends.
   - With several rows selected: the same text with the buttons "&Skip" and "A&bort". Skip goes
     on to the next commit. Abort ends the run at once and does not write `MERGE_MSG`.
5. After the loop, when the collected text is not empty, it is written to `MERGE_MSG` in the
   worktree's git directory.
6. When at least one revert succeeded, a box says "Revision(s) reverted. All changes are
   integrated into your working tree now." with the buttons "&OK" and "Commit". Commit opens the
   Commit dialog on the log's path. The Commit dialog then starts with the collected message,
   because it reads `MERGE_MSG`. After either button, the log reloads.

KoopaGit:

- `LogActions::revert` no longer uses `git_job` and its "&Commit..." button in a progress window.
  It runs the reverts one at a time on `crate::worker::background`. Each step runs one
  `git revert`, and on success reads `MERGE_MSG` from `Repo::git_dir()`. Back on the UI thread,
  the step adds the text to the collected message, or shows the failure box. Then it starts the
  next step, or ends the run.
- Pure functions, each with tests:
  - `pub fn revert_args(id: &str, parent: u32) -> Vec<String>`: `["revert", "--no-edit",
    "--no-commit", "-m", "<parent>", "<id>"]`, without `-m <parent>` when `parent` is 0.
  - `pub fn revert_parent(selected_commits: usize, k: u32) -> u32`: `k` when exactly one commit is
    selected, and 0 otherwise.
  - `pub fn append_revert_message(collected: &mut String, file_text: &str)`: step 3's rule.
- The texts and buttons are upstream's, as listed in steps 1, 4 and 6. "Failed revert" and git's
  error are on separate lines. The confirmation's old texts ("Do you really want to revert ...")
  go away.
- When a revert failed and no later one succeeded, the log also reloads, because git changed the
  working tree. Upstream does not refresh in that case. This is not a visible divergence: the
  working-tree row only shows the real state sooner.
- No progress window opens for several commits. Upstream shows a small progress window with the
  current commit and a Cancel button. KoopaGit has no such window. The reverts run in the
  background, and the Log stays usable. This is recorded in `docs/divergences.md`.

## Part 4: Sync's "Search log messages"

- `LogMask::sync()` returns the default mask without the `FindEntry` bit. Its doc comment says
  why: Sync has no filter box and KoopaGit has no Find dialog.
- The Log dialog keeps the entry. There it focuses the filter box, as today.
- `sync.rs` keeps `find: Rc::new(|| {})`, with a comment that the menu never shows the entry.
- `docs/divergences.md`, "Log menus" table: a new row "Sync In/Out Commits: Search log messages".
  Upstream opens the Find dialog. KoopaGit does not show the entry, because Sync has no filter
  box and there is no Find dialog yet. The same reason as the existing RefLog row.

## Part 5: The message pane's menu

Upstream (`LogDlg.cpp:1522-1523`) opens the message-pane menu only when exactly one log row is
selected. With none or several, a right-click on the pane shows nothing.

- `log.slint`: the message pane's `DynMenuArea` gets `enabled: root.message-menu-enabled;`.
  `DynMenuArea` inherits Slint's `ContextMenuArea`, which shows no menu when it is not enabled. A
  new `in property <bool> message-menu-enabled` is added to the Log window.
- `log.rs` sets `message-menu-enabled` to `sel.len() == 1` wherever it updates the message pane
  for a new selection.
- The building of the menu moves into a pure function
  `fn message_menu(selected: usize, real_commit: bool, has_text_selection: bool) -> Option<Menu>`.
  It returns `None` unless `selected` is 1. `on_message_menu` returns an empty model for `None`,
  so a menu built in a race with a selection change is empty too. The entries for one row are as
  today.

## Documentation

- `docs/spec/spec-menus.md` §2.3:
  - The GNUDIFF1 row names the three commands of Part 2. "Only Merged Files" is `-c`, not `--cc`.
  - The REVERTREV row says that the message of every reverted commit is collected into
    `MERGE_MSG`, not only the merge messages, and names the "OK / Commit" box.
- `docs/divergences.md`, "Log menus" table:
  - The row "Unified diff All Parents / Only Merged Files" names the new commands
    (`diff-tree -r -p -m --stat` and `-c --stat`).
  - The new row from Part 4.
  - A new row "Revert changes by these commits": no progress window for several commits.

## Tests

In `logactions.rs` and `menus/log.rs`, as unit tests with no window:

- `change_set_patch_args("abc")` is `["format-patch", "--stdout", "abc~1..abc"]`.
- `merge_diff_args` for each of the three `k`, with and without `context`. The extra-changes line
  is `["diff-tree", "--cc", "<id>"]` and differs from the Only Merged Files line.
- `has_extra_changes`: true for `"<id>\ndiff --cc f\n..."`. False for `"<id>\n"`, for an empty
  output, and when the first line is another hash.
- `revert_args` with parent 0 and parent 2. `revert_parent(1, 2)` is 2, `revert_parent(1, 0)` is
  0, and `revert_parent(3, 2)` is 0.
- `append_revert_message`: two messages, one with `\r\n` line ends and trailing blank lines, give
  `"<first>\n\n<second>\n"`.
- `LogMask::sync()` does not contain `FindEntry`, and the Sync menu built with it has no
  "Search &log messages..." entry. `LogMask::default_log()` still contains it.
- `message_menu(0, ..)` and `message_menu(2, ..)` are `None`. `message_menu(1, true, false)` has
  "Cop&y" disabled, "Copy all information to clipboard" and "Edit &Notes".

One test against a real repository, in the existing pattern of the `logactions.rs` tests that use
a temporary directory: two commits reverted one after the other with `revert_args`, each followed
by reading `MERGE_MSG` with `append_revert_message`. The collected text holds both
`Revert "<subject>"` messages, in order, separated by a blank line.

## To-dos

None.

## Decisions

### Decision 1: Where does "Search log messages" go in Sync?

- **Hide it in Sync.** Remove the `FindEntry` bit from `LogMask::sync()` and record the
  divergence.
- **Add a filter box to Sync's commit lists and focus it.** New UI in the Sync dialog.
- **Build a Find dialog for log lists.** Matches upstream, and would also serve the Log and RefLog.

**Recommended:** hide it in Sync.
**Chosen:** hide it in Sync.
**Why:** the issue allows either way, and the RefLog already hides the entry for the same reason
(`docs/divergences.md`). A Find dialog is a feature of its own that the Log, RefLog and Sync
would share, and is better done once for all three.

### Decision 2: How do the reverts run?

- **One step at a time on a background worker, with upstream's boxes.** The Log reads
  `MERGE_MSG` after each revert, asks Skip or Abort on a failure, and ends with the "OK / Commit"
  box. There is no progress window.
- **Keep the progress window with git's output.** The progress job would need a new hook that
  runs after each command to read `MERGE_MSG`, and a way to ask Skip or Abort mid-run. That
  changes `ProgressJob`, which about 30 callers build.
- **Write the revert messages without reading `MERGE_MSG`.** Build `Revert "<subject>"` texts in
  KoopaGit and run one `git revert` with all commits. This copies git's message format, which
  `revert.reference` and future git versions change.

**Recommended:** one step at a time on a background worker.
**Chosen:** one step at a time on a background worker.
**Why:** it gives upstream's message, buttons and Skip/Abort exactly, keeps the Log responsive,
and touches only `logactions.rs`. The only loss is the small progress window, which is recorded
as a divergence.

### Decision 3: Which `-m` rule does a revert use?

- **Upstream's rule.** `-m <k>` only when exactly one commit is selected and a "Parent n"
  sub-entry chose `k`. Several commits get no `-m`, so a merge among them fails with git's error
  and the Skip/Abort box.
- **Today's rule.** `-m <k or 1>` for every merge commit in the selection.

**Recommended:** upstream's rule.
**Chosen:** upstream's rule.
**Why:** TortoiseGit is the spec, and the menu for several commits has no "Parent n" choice, so
today's code picks parent 1 without asking the person.

### Decision 4: How does "Compare change sets" open the two patches?

- **Through `diffcmd::start_diff`.** The configured diff tool, or the built-in viewer, with the two
  `.patch` files and the two full hashes as names.
- **Through the unified-diff viewer.** Shows one patch, not a comparison of two.

**Recommended:** through `diffcmd::start_diff`.
**Chosen:** through `diffcmd::start_diff`.
**Why:** it is KoopaGit's `StartExtDiff`, which upstream calls here, and it already picks the
configured tool by file extension.

### Decision 5: How is the message-pane menu kept from opening?

- **Disable the menu area.** A Slint property `message-menu-enabled`, set to "exactly one row
  selected", turns the pane's `ContextMenuArea` off. The menu builder also returns nothing then.
- **Return an empty menu only.** Slint may still open an empty popup.

**Recommended:** disable the menu area.
**Chosen:** disable the menu area.
**Why:** a disabled `ContextMenuArea` shows nothing, which is upstream's behaviour. The empty model
from the builder covers a right-click that races a selection change.

### Decision 6: Does the merge diff read `diff.context`?

- **Yes, as upstream.** One `git config` call on the background job, and `--unified=<n>` when it
  is set.
- **No.** Git's default of 3 lines of context.

**Recommended:** yes, as upstream.
**Chosen:** yes, as upstream.
**Why:** it is part of upstream's command line, and `git diff-tree` ignores the setting unless it
is passed. The extra call runs off the UI thread.
