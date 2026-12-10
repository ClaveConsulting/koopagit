# Commit dialog: the missing checks on OK, merge hint, and small parity gaps

Issue: #80

## Goal

The Commit dialog asks the same questions and shows the same hints as TortoiseGit's `CCommitDlg` (`docs/spec/spec-dialogs.md` §2.1). Every question is asked in the dialog's notice bar, as the dialog already does for its other questions (divergence "Questions inside dialogs").

The issue's audit was made at commit 62a9153. Each of its 15 points was checked again against the current code (commit 2b36550, `crates/koopagit-dialogs/src/commit.rs` and `crates/koopagit-ui/ui/commit.slint`). None of the 15 is done yet, so all of them are in scope. The work for #42 and #14 moved the file-list load to a worker and fixed the editor's size. It did not touch these points.

Two more defects were found on the way and are fixed here, because points 3 and 6 depend on them:

- `BugTraq::valid_id("")` returns false while `bugtraq.number` is on, and `bugtraq.number` defaults to on. So every commit without a Bug-ID stops with "Only numbers (optionally separated by commas)\nare allowed!". Upstream's `CheckBugID` accepts an empty Bug-ID.
- `Repo::bugtraq()` reads `bugtraq.warningifnoissue`. Upstream's key is `bugtraq.warnifnoissue` (`ProjectProperties.h`, `BUGTRAQPROPNAME_WARNIFNOISSUE`).

Out of scope: the "Show diff to last commit" check box (the issue's evidence mentions it, but its goal list does not), staging support, the "View Patch" pane, and "Don't show this message again" check boxes (see Decision 2).

## Upstream texts

The build uses these texts as they are written here. `\n` is a line break.

| Where | Upstream ID | Text | Buttons |
|---|---|---|---|
| Dirty submodule | `IDS_COMMITDLG_SUBMODULEDIRTY` | See below. `%s` is the submodule's path. | `Commit` / `Ignore` / `Cancel` |
| Detached HEAD | `IDS_PROC_COMMIT_DETACHEDWARNING` | `Current HEAD is detached, you are working on (no branch).\nDo you want to create a branch now?` | `Yes` / `No` / `Cancel` |
| No issue number | `IDS_COMMITDLG_NOISSUEWARNING` | `You haven't entered an issue number!\nAre you sure you want to commit without an issue number?` | `Yes` / `No` |
| Conflict hint | `IDS_CONFLICT_HINT_IN_COMMIT_MESSAGE` | See below. | `Ignore` / `Abort` |
| Tag of the same name | `IDS_B_SAMETAGNAMEEXISTS` | `A tag with the same name as your entered branch name already exists (so the short ref is ambiguous).\nThis can cause problems so you should avoid it.` | `Continue` / `Abort` |
| User data | `IDS_PROC_NOUSERDATA` | `User name and email must be set before commit.\nDo you want to set these now?` (unchanged) | `Yes` / `No` (message box, as today) |
| Merge hint | `IDS_COMMIT_MERGE_HINT` | See below. | `OK` |
| Unversioned files | `IDS_COMMITDLG_NOTHINGTOCOMMITUNVERSIONED` | `No files were changed or added since\nthe last commit.\nDo you want to see the unversioned files?` (unchanged) | `Yes` / `No` |
| Empty file list | `IDS_COMMITDLG_NOTHINGTOCOMMIT` | `No files were changed or added since\nthe last commit.` | none |
| Cancel | `IDS_REALLYCANCEL` + `\n\n` + `IDS_HINTLASTMESSAGES` | `Are you sure you want to cancel?\n\nHint: Recently used commit messages are available using the context menu of the text field.` | `Yes` / `No` |
| Author date | literal in `CommitDlg.cpp` | `Invalid time` | none (error) |

Three upstream strings are longer than the parts that could be read for this spec. Each one starts with the upstream sentence. When the build can read upstream's `src/Resources/TortoiseProcENG.rc`, it replaces the text below with the full English string under the ID named, unchanged. When it cannot, it uses the text below as written.

- `IDS_COMMITDLG_SUBMODULEDIRTY`: `The submodule "%s" is dirty.\nMerely committing the superproject cannot track or save such changes to the submodule.\nDo you want to commit the submodule now, or ignore its changes?`
- `IDS_CONFLICT_HINT_IN_COMMIT_MESSAGE`: `It looks as if there is a conflict hint (a line like "# Conflicts:") in your commit message.\nGit adds this hint for command-line users; it is not needed in the message.\nDo you want to ignore this warning and keep the lines, or abort and edit the message?\nThe lines can be removed automatically with the setting "Strip lines starting with "#" in commit messages".`
- `IDS_COMMIT_MERGE_HINT`: `The commit you are composing is a special commit. It is a merge commit and, thus contains your changes and the changes of the merged branch(es).\nDo not uncheck any files unless you really know what you are doing. Conflicts have to be resolved manually. See the help for more information.`

The RC file escapes a quote as `""`. In Rust this becomes one `"`.

## Part 1: core (`crates/koopagit-core`)

1. **`Repo::cherry_pick_active()`** in `commit.rs`, next to `merge_active()`: true when `<git dir>/CHERRY_PICK_HEAD` exists.
2. **Identity.** A pure function `commit::missing_identity(env, config) -> bool`, where `env` and `config` are lookups (`Fn(&str) -> Option<String>`). It resolves four values the way upstream's getters do, and returns true when any of them is empty after trimming:
   - author name: env `GIT_AUTHOR_NAME`, else config `author.name`, else `user.name`;
   - author email: env `GIT_AUTHOR_EMAIL`, else `author.email`, else `user.email`;
   - committer name: env `GIT_COMMITTER_NAME`, else `committer.name`, else `user.name`;
   - committer email: env `GIT_COMMITTER_EMAIL`, else `committer.email`, else `user.email`.

   An empty env value counts as unset and falls through. Upstream reads `GIT_AUTHOR_EMAIL` for the committer email, which looks like a slip; KoopaGit reads `GIT_COMMITTER_EMAIL`, as git does. `Repo::missing_identity()` calls it with `std::env::var` and `git config --get`.
3. **`BugTraq` fixes** in `bugtraq.rs`:
   - `valid_id` returns true for an id that is empty after trimming.
   - The key read for `warn_if_no_issue` becomes `bugtraq.warnifnoissue`.
   - New `has_issue(&self, id: &str, message: &str) -> bool`: true when `id` is not blank, or when `bugtraq.logregex` is set and its first line (the expression that finds issue references) matches `message`. An invalid expression counts as no match. Use the `regex` crate, which `koopagit-core` already depends on.
4. **Conflict hints.** A pure function `commit::has_conflict_hints(message: &str, comment_char: char) -> bool`: true when `message` contains `"\n{c} Conflicts:\n{c}\t"` at a byte position above 0 (upstream's `Find(...) > 0`). Line endings are `\n` (the Slint editor gives `\n`).
5. **Author date.** A pure function `commit::valid_author_date(text: &str) -> bool`: true only for `YYYY-MM-DDTHH:MM:SS` (the format the field shows today), with year 1970 to 2099, a real calendar day (leap years included), hour 0 to 23, minute and second 0 to 59. Surrounding spaces are trimmed first.
6. **Dirty submodule.** `Repo::submodule_dirty(path: &str, unversioned: bool) -> bool`, as upstream does it:
   - unversioned: `git status --porcelain` run inside `<workdir>/<path>` prints anything;
   - otherwise: `git diff -- <path>` in the superproject prints output that ends with `-dirty\n`.
   - A git failure counts as not dirty.
7. **Settings key**: `keys::DO_NOT_AUTOSELECT_SUBMODULES = "DoNotAutoselectSubmodules"` in `settings.rs`.

## Part 2: the Commit dialog (`crates/koopagit-dialogs/src/commit.rs`)

### Before the dialog opens

- **`check_user_data`** (point 6) loops, as upstream does. While `Repo::missing_identity()` is true, it asks the `IDS_PROC_NOUSERDATA` message box. No ends the command with exit code 1. Yes runs the Settings dialog in this process, at the `gitconfig` page (`crate::settings::run(Some(&ctx.repo), ctx.settings.clone(), &ctx.launch("settings").with("page", "gitconfig"))`), waits until it closes, and checks again. When all four values are set, the Commit dialog opens.
- **`/wholeproject`** (point 13): when the invocation has `wholeproject`, "Show Whole Project" starts checked. The box stays enabled unless it is forced on today (no path, or the root). The per-repository value is still saved when the dialog closes, as today.

### On OK: checks, in this order

`try_commit` runs these steps in order. A step that asks a question shows it in the notice bar and stops. Answering it runs `try_commit` again from the top, with that step marked as answered in `State::confirmed`, as the existing steps do. A click on Commit clears all answers.

1. **Conflicted files** (exists): `One or more files are in a conflicted state.` with OK / Ignore.
2. **New branch** (exists, extended for point 5):
   - an empty or invalid name: the existing error;
   - a branch `refs/heads/<name>` exists: the existing error;
   - **new:** a tag `refs/tags/<name>` exists: the `IDS_B_SAMETAGNAMEEXISTS` question, Continue / Abort. Continue goes on. Abort closes the notice and stops.
3. **Bug-ID** (exists, moved up to upstream's place): the "Only numbers" error. An empty Bug-ID passes (Part 1, step 3).
4. **Empty message** (exists).
5. **No issue number** (new, point 3): when `bugtraq.warnifnoissue` is on and `has_issue(bug_id, message)` is false, the `IDS_COMMITDLG_NOISSUEWARNING` question, Yes / No. Yes goes on. No stops.
6. **Template not edited** (exists).
7. **Signed-off-by** (exists).
8. **Conflict hints** (new, point 4): skipped when `StripCommentedLines` is on, or when git config `core.cleanup` is `verbatim`, `whitespace` or `scissors`. The comment char is the first char of git config `core.commentchar`; an empty value or `auto` means `#`. When `has_conflict_hints` is true, the `IDS_CONFLICT_HINT_IN_COMMIT_MESSAGE` question, Ignore / Abort. Ignore goes on. Abort stops and focuses the message editor.
9. **Nothing to commit** (exists).
10. **Dirty submodules** (new, point 1): skipped when "Message only" is on. For each checked row whose `is_dir` is true, in list order, that the user has not already ignored during this click: when `Repo::submodule_dirty(path, action == Unversioned)` is true, the `IDS_COMMITDLG_SUBMODULEDIRTY` question with the path, Commit / Ignore / Cancel.
    - Commit starts `/command:commit /path:<workdir>/<path>` (a separate Commit dialog for the submodule) and stops. This commit is not made; the dialog stays open.
    - Ignore adds the path to `State::ignored_submodules` and goes on to the next submodule.
    - Cancel stops.
    - `State::ignored_submodules` is cleared with `confirmed` on each click on Commit.
11. **Author date** (new, point 15): when "Set author date" is on and not ("Amend" and "Reset"), and `valid_author_date(date_text)` is false, the error notice `Invalid time`. It stops.
12. **Detached HEAD** (new, point 2): when HEAD has a commit, `current_branch()` is `None`, and "new branch" is unchecked, the `IDS_PROC_COMMIT_DETACHEDWARNING` question, Yes / No / Cancel.
    - Yes checks "new branch" and puts the focus in the branch name field. It stops; the user types a name and clicks Commit again.
    - No goes on.
    - Cancel stops.
13. **Pre-commit hook** (exists, moved to the end, see Decision 3), then the job is built as today.

### State and hints

- **Merge hint** (point 7): when a merge is active, the dialog opens with the `IDS_COMMIT_MERGE_HINT` notice (not an error) and an OK button. OK closes the notice. Any other notice replaces it. The "new branch" box is already disabled during a merge.
- **Amend during a cherry-pick** (point 8): `amend_enabled` is `has_head && !cherry_pick_active`.
- **Do not autoselect submodules** (point 9): a new check box, see Part 3. Its value is read from `DoNotAutoselectSubmodules` (default false) when the dialog opens, and saved when the dialog closes, next to `AddBeforeCommit`. `LoadRequest` gets `skip_submodules`. When it is true, a row whose `is_dir` is true is not pre-checked. As today, a reload keeps the check marks of rows already listed, so the box changes only rows that a later load adds, and the next dialog. Toggling it does not reload the list. The box is disabled while the list loads.
- **Unversioned files notice** (point 10): the notice gets the buttons Yes / No, under a new `Pending::ShowUnversioned`. Yes checks "Show Unversioned Files" and reloads the list (`invoke_refresh`). No closes the notice.
- **Empty list text** (point 11): the file list shows `No files were changed or added since\nthe last commit.` when it is not loading and has no rows.
- **Cancel** (point 12):
  - The question text gains the hint (table above).
  - "Changed" follows upstream: the message, trimmed, is not empty and differs from the template, or, while "Amend" is checked, from HEAD's message.
  - When the dialog actually closes through Cancel (after Yes, after the Restore question is answered with Restore or Keep, or with no question), the messages to keep are pushed to the commit message history (`History\commit<repo>`, `logmsgs`, `MaxHistoryItems`), the same store a successful commit writes. They are: the current message, when it changed; and while "Amend" is checked, the saved non-amend message, when it is not empty and differs from the template. The list is built by a pure function `cancel_history(...)` and pushed in `show` after the window closes, where the settings are saved today.
- **Close on end** (point 13): a pure function `commit_close_on_end(action, cli: Option<CloseOnEnd>, auto_close: u32) -> CloseOnEnd`. For Commit it is `cli`, else `CloseOnEnd::from_value(auto_close)`. For ReCommit and Commit & Push it stays `IfNoErrors` (`CommitDlg.cpp:902`). `cli` is `ctx.invocation.close_on_end()` and `auto_close` is `AutoCloseGitProgress` (default 0). Add `Context::close_on_end()` in `lib.rs` for "invocation, else setting", and use it in `export.rs`, `misc.rs` and `refs.rs:944`, which repeat that code today.

### Message editor (point 14)

- Above the editor's right edge, a small text shows the caret's `line/column`, both counted from 1 (upstream `IDC_TEXT_INFO`, `"%d/%d"`). The column counts characters, not bytes. A pure function `caret_line_col(text: &str, byte_offset: usize) -> (usize, usize)` computes it. An offset that is not on a character boundary or past the end is clamped to the nearest valid one before it.
- When git config `tgit.logwidthmarker` is a number above 0, a thin vertical line is drawn in the editor at that many characters from the text's left edge. When it is unset, 0 or not a number, no line is drawn (upstream initialises it to 0).
- The editor uses a monospace font so the line matches the text: `LogFontName` and `LogFontSize` (points; pixels are points × 4 / 3), as upstream's message editor does. When `LogFontName` is unset or blank, the bundled Cascadia Code is used. When `LogFontSize` is unset or outside 4 to 72, 9 points (12 px) is used. Use `diffpane::font_setting` for the lookup.

## Part 3: UI (`crates/koopagit-ui/ui`)

- **`common.slint`, `FileList`**: a new `in property <string> empty-text` (default `""`). When `busy` is false, there are no rows and `empty-text` is not empty, the list shows it centred and in the muted colour, as it shows `busy-text`. Other dialogs set nothing and look as before.
- **`commit.slint`**:
  - The message editor becomes a `TextInput` inside a `ScrollView`, as the Log's message pane (`log.slint`, `msg-input`) is built, because Slint's `TextEdit` does not expose the caret. It keeps: `text <=> root.message`, `wrap: word-wrap`, `single-line: false`, editing, the `edited => options-changed()` hook, the context menu (`DynMenuArea`), and the functions `message-cut`, `message-copy`, `message-paste`, `message-select-all` and `message-focus`. It fills the "Message:" group box (the #14 test in `tests/commit_layout.rs` must keep passing; adjust its element lookup only if the accessible role changes). When the caret moves out of view, the view scrolls to it, as Slint's `TextEditBase` does in `cursor-position-changed`. The editor has the theme's input background and border.
  - New properties: `message-font-family`, `message-font-size`, `width-marker-text` (a string of N `0` characters, set from Rust; empty for no marker), `caret-text` (the `line/column` text), and a callback `caret-moved(int)` with the caret's byte offset. The marker's x is the `preferred-width` of a hidden `Text` with the same font and `width-marker-text`, plus the editor's left padding, so the line sits at exactly N characters in the font actually used.
  - The branch name `LineEdit` takes the focus when it appears (`init => { self.focus(); }`), as upstream focuses it when "new branch" is checked. This covers the detached-HEAD Yes answer and a click on the box.
  - New check box `Do not autoselect submodules` in the row under the list, after the statistics text, bound to `in-out property <bool> no-autoselect-submodules`, disabled while `loading`.
  - The file list gets `empty-text: root.empty-text`, a new `in property <string> empty-text`.

## Divergences (`docs/divergences.md`)

- Extend the "Questions inside dialogs" row: the Commit dialog's questions and hints (dirty submodule, detached HEAD, no issue number, conflict hint, tag of the same name, merge hint, unversioned files, cancel) have no "Don't show this message again" check box, so they show each time.
- New row "Commit: detached HEAD": upstream's Yes opens the Create Branch dialog. KoopaGit's Yes checks "new branch" in the Commit dialog and waits for a name and a second click on Commit. Reason: Slint cannot nest modal dialogs.
- New row "Commit: order of the checks on OK": the pre-commit hook runs after all questions, not before the dirty-submodule question. Reason: each notice-bar answer runs the checks again from the top, and the hook must run only once per commit.
- New row "Commit: committer email": `CheckUserData` reads `GIT_COMMITTER_EMAIL` for the committer email, where upstream reads `GIT_AUTHOR_EMAIL`. Reason: git itself uses `GIT_COMMITTER_EMAIL`.

## Tests

Each pure rule gets unit tests in the module that holds it.

- `koopagit-core` `commit.rs`: `missing_identity` (each of the four values missing on its own; env wins over config; an empty env value falls through to config; `committer.*` wins over `user.*`); `has_conflict_hints` (git's `# Conflicts:\n#\tfile` block after a subject line is found; the same block at position 0 is not; another comment char such as `;`); `valid_author_date` (valid values; 1969 and 2100; February 29 in 2024 and in 2023; month 13; hour 24; a missing `T`; trailing text); `cherry_pick_active` on a temp repository with and without `CHERRY_PICK_HEAD`.
- `koopagit-core` `bugtraq.rs`: `valid_id("")` is true with `number` on; `has_issue` with a Bug-ID, with a `logregex` match, with neither, and with an invalid expression; `bugtraq.warnifnoissue` is read (a temp repository with that key set).
- `koopagit-core` `submodule_dirty`: a temp superproject with a submodule whose work tree has a changed file is dirty; a clean one is not.
- `koopagit-dialogs` `commit.rs`: `commit_close_on_end` (each action, with and without `/closeonend`, each `AutoCloseGitProgress` value); `caret_line_col` (start, after a line break, a multi-byte character, an offset past the end); `cancel_history` (unchanged, changed, amend with a saved non-amend message, a message equal to the template); `load_items` with `skip_submodules` (a directory row is not pre-checked, a file row is); the unversioned notice decision keeps its existing test.

## How the build checks it

`cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked` pass.

## To-dos

None.

## Decisions

### Decision 1: Which points does this item build?

- **All 15 points.** The re-check found none of them done.
- **Only the checks on OK (points 1 to 6).** The rest would wait for another item.

**Recommended:** all 15 points.
**Chosen:** all 15 points.
**Why:** the issue lists them as one goal, they all live in the same two files, and none is done yet.

### Decision 2: Are "Don't show this message again" check boxes added?

- **No.** Each question and hint shows every time, as the dialog's existing notice-bar questions do.
- **Yes, as a second button.** Each notice gets a "Don't show again" button that writes upstream's key (`CommitMergeHint`, `CommitMessageContainsConflictHint`, and so on).

**Recommended:** no.
**Chosen:** no.
**Why:** the issue does not ask for them, no notice bar in KoopaGit has one yet, and a notice does not block the dialog the way a message box does. The divergence is recorded.

### Decision 3: Where does the pre-commit hook run?

- **After all questions, just before the job is built.** Every answer reruns the checks from the top, so the hook runs once.
- **At upstream's place, before the dirty-submodule check.** An answer to a later question would run the hook again.

**Recommended:** after all questions.
**Chosen:** after all questions.
**Why:** a hook may rewrite the message or have side effects, and it must not run twice for one commit. The divergence is recorded.

### Decision 4: What does Yes do in the detached-HEAD question?

- **Check "new branch" in the Commit dialog and wait for a name.** The commit lands on the new branch, as upstream's does.
- **Start `/command:branch` in another process.** The Commit dialog would not know when the branch exists, and would commit on the detached HEAD meanwhile.

**Recommended:** check "new branch".
**Chosen:** check "new branch".
**Why:** it reaches upstream's outcome with the controls the dialog already has. The divergence is recorded.

### Decision 5: How does CheckUserData re-check after Settings?

- **Run the Settings dialog in this process and check again when it closes.** The same as upstream's modal loop.
- **Start Settings in another process and wait for it to exit.** It needs a new blocking spawn helper for the same result.

**Recommended:** run Settings in this process.
**Chosen:** run Settings in this process.
**Why:** `settings::run` already exists, and the Commit dialog opens after it in the same process, as the progress window already follows the Commit dialog.

### Decision 6: How does the editor show the caret position and the width marker?

- **Rebuild the editor as a `TextInput` in a `ScrollView`, with a monospace font.** The caret offset becomes readable, and the marker sits at a measured width.
- **Keep Slint's `TextEdit`.** It exposes no caret position, so point 14 cannot be built.

**Recommended:** rebuild as a `TextInput`.
**Chosen:** rebuild as a `TextInput`.
**Why:** it is the only way to read the caret, and the Log's message pane already uses the same build.

### Decision 7: Which font does the message editor use?

- **`LogFontName` / `LogFontSize`, defaulting to the bundled Cascadia Code at 9 points.** The settings upstream's editor uses, with a monospace default on every platform.
- **Always the bundled Cascadia Code.** It ignores the "Font for log messages" setting.

**Recommended:** `LogFontName` / `LogFontSize` with the bundled default.
**Chosen:** `LogFontName` / `LogFontSize` with the bundled default.
**Why:** it matches upstream, and the settings page already offers these keys. Upstream's default, Consolas, is missing on Linux and macOS, so an unset name falls back to the bundled font.

### Decision 8: What does "Do not autoselect submodules" change when it is toggled?

- **Only rows that a later load adds, and the next dialog.** The current check marks stay.
- **Re-apply the pre-check to all rows at once.** The user's own check marks would be overwritten.

**Recommended:** only later loads.
**Chosen:** only later loads.
**Why:** upstream passes the flag to the list's next status load, and the dialog already keeps check marks across reloads.

### Decision 9: Are the two bugtraq defects fixed here?

- **Yes.** An empty Bug-ID passes the number check, and `bugtraq.warnifnoissue` is read under upstream's name.
- **No, in a separate item.** Point 3 cannot be tested while every commit without a Bug-ID is refused.

**Recommended:** yes.
**Chosen:** yes.
**Why:** point 3 depends on both, and each fix is a one-line change with a test.
