# Switch, Create Branch/Tag, Merge, Reset and Stash: the missing follow-ups, prompts and /command:stashlist

Issue: #88

## Goal

The branch dialogs behave as `docs/spec/spec-settings-remote.md` §3.1-§3.5 describes. Each point
below was checked again against `main` at `c36315e`; all fifteen are still open.

Switch (`crates/koopagit-dialogs/src/refs.rs`, `switch`, `perform_switch`)

1. On failure without `--merge`, the progress dialog offers "Checkout with merge". It runs the
   same checkout again with `--merge`, in a new progress dialog with the Switch buttons.
2. A `--merge` checkout that exits 0 but leaves conflicts ends as a failure. The output gets the
   line "Has merge conflict", and the failure buttons show.
3. When "Create New Branch" names a branch that is also a tag, OK asks Continue / Abort.
4. "Pull" is offered only when HEAD is on a branch after the checkout. Today it shows after every
   successful checkout, also on a detached HEAD.

Create Branch / Create Tag (`branch_tag`)

5. When a branch and a tag would share the name, OK asks Continue / Abort.
6. In a bare repository the dialog opens, and "Switch to new branch" is disabled and off. Today
   `/command:branch` and `/command:tag` refuse a bare repository with "No working directory
   found", so the Log of a bare repository cannot create a branch or a tag.

Merge (`merge`, `merge_abort`)

7. When the merge fails with conflicts, an information box says so, with a "Do not show again"
   check box (key `MergeConflictsNeedsCommit`). "Resolve" and "Commit" are offered only when there
   are conflicts. Today they show after every failure.
8. When the user closes the progress dialog without a post-command button (Close, Escape, the
   title bar, or Abort) while the merge left conflicts, the Abort Merge dialog opens.
9. A typed merge message goes into the commit-message history, the list the Commit dialog's
   message menu offers.
10. In a git-svn repository a successful merge offers "SVN DCommit".

Reset (`crates/koopagit-dialogs/src/reset.rs`)

11. A failed reset offers "Retry". It runs the same reset again. While a bisect is active, a
    successful reset offers "Bisect good", "Bisect bad", "Bisect skip" and "Bisect reset".

Stash (`stash_save`, `stash_apply_pop`, `crates/koopagit-proc/src/main.rs`)

12. `/command:stashlist` is a known command name and behaves as upstream: upstream lists the name
    but has no command for it. KoopaGit shows "Command not implemented" and then the About box.
    The shell's "Stash List" keeps opening `/command:reflog /ref:refs/stash`.
13. The include-untracked warning has a "Do not show again" check box. Continue with the box
    checked writes `NoStashIncludeUntrackedWarning`. Stash Pop's "see the changes?" question has a
    check box that remembers the answer in `StashPopShowChanges`, or in
    `StashPopShowConflictChanges` when there are conflicts.
14. After Stash Save, "Stash Pop" and "Stash Apply" show only when `refs/stash` changed. Today they
    show after every success, also when git had nothing to stash.

Push and Pull with several selected paths (`crates/koopagit-proc/src/main.rs`)

15. When the launcher gets more than one path, Push and Pull run once for each path that is the
    root of a working tree, one after the other, as upstream's `PushCommand` and `PullCommand`
    loop over their paths. Today only the first repository found is used.

Every rule that decides a button, a prompt or a remembered answer is a pure function with unit
tests.

Out of scope: Merge's "Stash Save" that offers Merge again afterwards, the "Retry" after a failed
Abort Merge reset (upstream reopens Abort Merge), and the libgit2 reset with
checkout progress.

## What TortoiseGit does

Read from `src/TortoiseProc/` on TortoiseGit `master`: `AppUtils.cpp` (`PerformSwitch`,
`CreateBranchTag`, `DoMerge`, `Merge`, `GitReset`, `StashSave`, `StashPop`), `GitSwitchDlg.cpp`,
`CreateBranchTagDlg.cpp`, `MergeDlg.cpp`, `Commands/Command.cpp`, `Commands/PushCommand.cpp`,
`Commands/PullCommand.cpp`, `Commands/RefLogCommand.cpp` and `src/Resources/TortoiseProcENG.rc`.

- **Post-command buttons are decided when git ends.** `CProgressDlg` calls `m_PostCmdCallback`
  with git's exit status after the command, and the callback reads the repository then
  (conflicts, HEAD, `refs/stash`, bisect state) to choose the buttons. `m_PostExecCallback` runs
  before that and may turn a success into a failure with an extra output line.
- **Switch.** With `--merge`, exit code 0 with working-tree conflicts is changed to a failure
  with the extra message "Has merge conflict" (`m_PostExecCallback`). On failure the buttons are
  "Resolve" (with `--merge` and conflicts), "Stash Save" (without `--merge`), "Retry" (calls
  `PerformSwitch` again with the same arguments) and "Checkout with merge" (without `--merge`; it
  calls `PerformSwitch` again with `bMerge = true`). On success, "Pull" is added only when
  `GetCurrentBranchFromFile` finds a branch, read when git ended.
- **How the progress dialog closes.** A post-command button ends the dialog with `IDOK`. Cancel,
  the title-bar close and Escape after a failure end it with `IDCANCEL`, as does Abort while git
  runs.
- **Name clashes.** `CGitSwitchDlg::OnOK` and `CCreateBranchTagDlg::OnOK` ask a Continue / Abort
  question when the branch name is also a tag name; Abort keeps the dialog open.
- **Create Branch in a bare repository.** "Switch to new branch" is disabled when
  `GitAdminDir::IsBareRepo` holds. The Log opens Create Branch and Create Tag for bare
  repositories too.
- **Merge.** On failure with working-tree conflicts, `CMessageBox::ShowCheck` shows the
  "MergeConflictsNeedsCommit" information box, and "Resolve" and "Commit" are added. "Merge
  unrelated history" and "Stash Save" follow. On success, "SVN DCommit" is added in a git-svn
  repository. When `DoModal` returns `IDCANCEL` and `HasWorkingTreeConflicts()` is 1,
  `CAppUtils::MergeAbort` runs. The Merge dialog adds a non-empty, non-default message to the
  commit-message history (`docs/spec/spec-settings-remote.md` §3.3).
- **Reset.** On failure: "Retry", which runs the same reset again. On success while bisecting:
  "Bisect good", "Bisect bad", "Bisect skip" and "Bisect reset", which run the bisect operation.
- **Stash.** The include-untracked warning is a `ShowCheck` box; only Continue is remembered.
  `StashSave` reads the `refs/stash` hash before git runs and compares it afterwards; "Stash Pop"
  and "Stash Apply" are added only when it changed. `StashPop` asks "see the changes?" with a
  check box that remembers the answer under `StashPopShowChanges`, or
  `StashPopShowConflictChanges` when there were conflicts.
- **`stashlist`.** `Command.cpp` has `{ cmdStashList, L"stashlist" }` in its name table, but
  `CreateRawCommand` has no `case` for it. It falls through to `default`, which shows the message
  box "Command not implemented" and then runs `AboutCommand`. The shell's "Stash List" launches
  `/command:reflog /ref:refs/stash`.
- **Push and Pull with several paths.** With more than one path, each `Execute` loops over the
  path list. A path that is neither a working-tree root nor a bare repository is skipped and makes
  the result false. For the others, the current directory is set to the path and `CAppUtils::Push`
  or `CAppUtils::Pull` runs; the results are combined with `&=`. With one path, it runs once.

## Part 1: the progress dialog decides at the end (`crates/koopagit-dialogs/src/progress.rs`)

Points 1, 2, 4, 7, 11 and 14 need buttons that depend on the repository after git ends. Point 7
needs a message box when the job ends, and point 8 needs to know how the window was closed.

### Conditions on buttons

`When` gets two variants:

```rust
#[derive(Debug, Clone, PartialEq)]
pub enum When {
    Success,
    Failure,
    Always,
    FailureWith(&'static str),
    /// On success when the check holds after git ended.
    SuccessIf(Check),
    /// On failure when the check holds after git ended.
    FailureIf(Check),
}

/// A question about the repository, asked on the job's thread after the commands.
#[derive(Debug, Clone, PartialEq)]
pub enum Check {
    /// HEAD is on a branch (not detached, not unborn).
    OnBranch,
    /// The index has unmerged entries (`git diff --name-only --diff-filter=U` is not empty).
    Conflicts,
    /// The ref's id differs from `before` (`None`: the ref did not exist).
    RefChanged { name: String, before: Option<String> },
    /// `<git dir>/BISECT_START` exists.
    Bisecting,
}
```

`When` loses `Copy` and `Eq`, because `Check` holds a `String`; the few places that copy a `When`
clone it.

The thread that filters the buttons today evaluates each `Check` once, with the job's `Git`, and
keeps the answers for the rest of the end handling. The rule that keeps a button is a pure
function `fn shows(when: &When, ok: bool, text: &str, facts: &Facts) -> bool`, where `Facts`
holds the answers. It is unit-tested for every variant.

`Check` reads through `Git` (`rev-parse`, `diff --diff-filter=U`, the git dir from
`rev-parse --git-dir`), so it works from the job thread without a `Repo`.

### A success that is a failure

`ProgressJob` gets one new field, `end: EndRules`, with a `Default` that does nothing. Each of the
33 existing `ProgressJob { .. }` literals adds `end: EndRules::default()`.

```rust
#[derive(Debug, Clone, Default)]
pub struct EndRules {
    /// On success, when this check holds, the job ends as a failure and this line is added.
    pub fail_if: Option<(Check, &'static str)>,
    /// Shown in a message box when the job ends and the rule's `When` holds.
    pub notice: Option<EndNotice>,
}

#[derive(Debug, Clone)]
pub struct EndNotice {
    pub when: When,
    pub text: String,
    /// The settings key that hides the box once the user checked "Do not show again".
    pub hide_key: &'static str,
}
```

`fail_if` runs after the commands and before the buttons are chosen. When it turns the result into
a failure, the line is pushed to the output, the status shows "Failed", the failure buttons show
and `run` returns `false`. The pure rule is `fn ends_ok(ok: bool, fail_if: bool) -> bool`, tested.

`notice` shows, when the window gets its buttons, a non-blocking message box: the text, one "OK"
button and the check box "Do not show again". It does not show when the setting `hide_key` is
true. When the user checks the box and clicks OK, `hide_key` is set to true and saved. This needs
a new `msgbox::ask_async_with_check(title, text, buttons, default, check, on_answer)` that hands
the check box state to `on_answer`, built like `ask_async_default`.

### New kinds of buttons

`PostAction` gets an optional `job: Option<Box<ProgressJob>>`, made with
`PostAction::job(label, when, job)`. Clicking it starts that job in a new progress window, with
its own buttons and end rules, and closes this one. Switch's "Checkout with merge" uses it.

`PostAction::rerun(label, when)` marks a button that starts this same job again, with its buttons,
in a new window. Reset's "Retry" uses it. When the first window was started with an `on_done`
callback (`progress::start`), each rerun's end calls that callback too, so the Log refreshes after
a successful retry. The callback type becomes `Rc<dyn Fn(bool)>` for this.

`post_caption` adds the upstream access keys for the new labels: "Checkout with merge" gives
"Checkout with &merge", "Stash Pop" gives "Stash &Pop", "Stash Apply" gives "Stash &Apply",
"SVN DCommit" gives "SVN &DCommit". The bisect labels keep no access key.

### How the window was closed

`run_with_output` and `run` keep their results. A new `run_ended(job) -> Ended` returns:

```rust
pub struct Ended {
    pub ok: bool,
    pub output: String,
    /// The window ended without a post-command button: Close, Escape or the
    /// title bar after git ended, or Abort while git ran.
    pub closed: bool,
}
```

This is upstream's `IDCANCEL`. After a success KoopaGit's Close also counts, while upstream's
Escape returns `IDOK` there. Merge only reads `closed` together with conflicts, and a merge with
conflicts never ends as a success, so the difference does not show. Merge reads it for point 8.

## Part 2: Switch (`refs.rs`)

`perform_switch` builds its job in a pure function `switch_job(facts, opts) -> ProgressJob`, so
the buttons are testable. `facts` holds the workdir, the window title, whether `.gitmodules`
exists and the close-on-end choice; `opts` is the `SwitchOptions`.

- Success: "Update submodules" (when `.gitmodules` exists), "Merge", "Pull" with
  `When::SuccessIf(Check::OnBranch)`, "Commit".
- Failure, with `--merge`: "Resolve" with `When::FailureIf(Check::Conflicts)`. Without
  `--merge`: "Stash Save".
- Failure: "Retry", now a `PostAction::rerun`: it runs the same checkout again, as upstream calls
  `PerformSwitch` again with the same arguments. Today it reopens the Switch dialog.
- Failure without `--merge`: "Checkout with merge", a `PostAction::job` holding
  `switch_job(.., opts with merge = true)`. That job has no "Checkout with merge" of its own.
- With `--merge`: `end.fail_if = Some((Check::Conflicts, "Has merge conflict"))`.

The "Resolve" button keeps launching `/command:resolve`. Upstream's Switch "Resolve" launches
`/command:commit`, which looks like an upstream slip; it is not copied.

The Create New Branch name clash (point 3): when "Create New Branch" is checked and
`refs/tags/<name>` exists, OK does not close the dialog. It shows in the notice bar upstream's
`IDS_B_SAMETAGNAMEEXISTS` text, "A tag with the same name as your entered branch name already
exists (so the short ref is ambiguous).\nThis can cause problems so you should avoid it.", with
the buttons "Continue" and "Abort". Continue finishes the OK; Abort clears the notice and keeps
the dialog open. The Switch dialog's notice bar gets
`notice-buttons` and `notice-clicked` in `crates/koopagit-ui/ui/refs.slint`, as the Stash dialog
has. The check runs after the "branch exists" check, so a refusal still wins. The pure rule
`fn tag_clash(new_branch: Option<&str>, tag_exists: bool) -> bool` is tested.

## Part 3: Create Branch / Create Tag (`refs.rs`)

- **Name clash (point 5).** After the existing checks pass, OK checks the other namespace:
  `refs/tags/<name>` for a branch, `refs/heads/<name>` for a tag. When it exists, the notice bar
  shows, with the buttons "Continue" and "Abort":
  - for a branch, `IDS_B_SAMETAGNAMEEXISTS`: "A tag with the same name as your entered branch
    name already exists (so the short ref is ambiguous).\nThis can cause problems so you should
    avoid it."
  - for a tag, `IDS_T_SAMEBRANCHNAMEEXISTS`: "A branch with the same name as your entered tag
    name already exists (so the short ref is ambiguous).\nThis can cause problems so you should
    avoid it."

  Continue finishes the OK; Abort clears the notice and keeps the dialog open. The Branch/Tag
  dialog gets `notice-buttons` and `notice-clicked` like Switch. The pure rule
  `fn clash_text(is_tag: bool) -> &'static str` is tested. In these texts `\n` is a line break.
- **Bare repository (point 6).** `branch` and `tag` become `Needs::WorkingTreeOrBare` in
  `COMMANDS`. `branch_tag` opens the repository with `Repo::discover_including_bare` in its OK
  handler. In a bare repository `switch_enabled` is false and `switch_to` is false, whatever
  `NewBranchSwitchTo` says, and OK does not save `NewBranchSwitchTo`. The comment "KoopaGit only
  opens work trees" goes. The pure rule `fn switch_to_new_branch(bare: bool, setting: bool) ->
  (bool, bool)` (enabled, checked) is tested.

## Part 4: Merge (`refs.rs`)

The merge job is built by a pure `merge_job(facts, opts) -> ProgressJob`, where `facts` holds
`is_git_svn`, whether the version is a local branch, and the workdir:

- Failure with `When::FailureIf(Check::Conflicts)`: "Resolve", "Commit".
- Failure with the "refusing to merge unrelated histories" text: "Merge unrelated history", as
  today.
- Failure: "Stash Save".
- Success, with `--no-commit` or `--squash`: "Commit". Otherwise "Remove branch" (local branch
  only) and "Push", as today.
- Success in a git-svn repository (`RepoState::is_git_svn`): "SVN DCommit", which launches
  `/command:svndcommit` (point 10).
- `end.notice`: `When::FailureIf(Check::Conflicts)`, `hide_key: "MergeConflictsNeedsCommit"`,
  caption "KoopaGit", and upstream's `IDS_NEED_TO_RESOLVE_CONFLICTS_HINT` text (point 7):

  > While merging, i.e. integrating changes of another (remote) branch into your local branch, a
  > conflict in at least one file occurred. This means that you need to resolve this manually
  > (i.e., you need to integrate your changes into a file which was also modified on another
  > branch).
  >
  > After resolving all files, you need to perform a commit in order to complete the merge.
  >
  > If you want to abort the merge, do a hard reset on HEAD or select abort merge on the context
  > menu.
  >
  > See help for more information.

  The paragraphs are separated by one empty line (`\n\n`), and each paragraph is one line.

`merge` runs the job with `run_ended`. When `closed` is true and the working tree has conflicts
afterwards, it opens the Abort Merge dialog by calling `merge_abort` (point 8). The pure rule
`fn opens_abort(closed: bool, conflicts: bool) -> bool` is tested.

Point 9: when the user clicks OK with a message that is not empty and not `<Auto Generated by
Git>`, and Squash is off, the trimmed message is pushed to the commit-message history:
`settings.push_history(r"History\commit<workdir_key>", "logmsgs", message, MaxHistoryItems)`,
the same list and key that `commit.rs` uses, and the settings are saved. The history key is built
by one shared function in `commit.rs` that both dialogs call.

## Part 5: Reset (`reset.rs`)

The reset job is built by a pure `reset_job(workdir, kind, rev, submodules) -> ProgressJob`:

- Failure: "Retry", a `PostAction::rerun` (point 11).
- Success, hard reset: "Clean up", and "Update submodules" when `.gitmodules` exists, as today.
- Success with `When::SuccessIf(Check::Bisecting)`: "Bisect good", "Bisect bad", "Bisect skip"
  and "Bisect reset". Each launches `/command:bisect` with `/good`, `/bad`, `/skip` or `/reset`
  and the workdir as path, the command `misc::bisect` already implements.

The Log's refresh callback runs after the first run and after each Retry.

## Part 6: Stash (`refs.rs`)

- **Include-untracked warning (point 13).** The notice bar gets an optional check box:
  `NoticeBar` in `crates/koopagit-ui/ui/msgbox.slint` gains `in property <string> check-text`
  and `in-out property <bool> checked`, shown only when `check-text` is not empty. The Stash
  dialog passes `notice-check-text` and `notice-checked` through. The warning shows the check box
  "Do not show again". Continue with the box checked sets `NoStashIncludeUntrackedWarning` to true
  and saves the settings; Abort never writes it, as upstream remembers only Continue.
- **Stash Save buttons (point 14).** Before the job starts, `stash_save` reads the id of
  `refs/stash` (`None` when it does not exist). "Stash Pop" and "Stash Apply" use
  `When::SuccessIf(Check::RefChanged { name: "refs/stash", before })`.
- **Stash Pop "see changes?" (point 13).** `stash_apply_pop` with `pop` follows upstream's
  `StashPop(hwnd, 1)`. The key is `StashPopShowConflictChanges` when the output has `CONFLICT`,
  else `StashPopShowChanges`. The key is a DWORD that holds the remembered button as upstream's
  `CMessageBox::ShowCheck` stores it: 6 (`IDYES`) or 7 (`IDNO`). When it holds 6 or 7, nothing
  is asked and that answer is used: Yes opens `/command:repostatus`. Otherwise (unset or any other
  value) the question is asked with `msgbox::ask_with_check`, the buttons "Yes" and "No", and the
  check box "Do not show again"; with the box checked, the clicked answer is stored. Stash Apply
  keeps its plain Yes / No question with no check box, as upstream. The pure rules
  `fn remembered_answer(value: u32) -> Option<bool>` and
  `fn see_changes_key(conflicts: bool) -> &'static str` are tested. The question's last line is
  upstream's `IDS_SEECHANGES`, "Do you want to see changes?"; today it says "Do you want to see the
  changes?". Both keys are already in the Saved Data page's "Stored decisions" list, so "Clear"
  there forgets the answer.

## Part 7: the launcher (`crates/koopagit-proc/src/main.rs`)

- **`stashlist` (point 12).** `("stashlist", Needs::Nothing)` joins `COMMANDS` after `stashpop`.
  Its dispatch arm shows the error box "Command not implemented" with the caption "KoopaGit", then
  the About box, and returns 1. The generic "Command not implemented: /command:..." arm is not
  used for it, because upstream shows the About box after its message.
- **Push and Pull over several paths (point 15).** When the command is `push` or `pull` and the
  launcher got more than one path, `main` does not pick one repository. For each path in the
  given order:
  - When `Repo::discover(path)` succeeds and its workdir equals the path, both canonicalized
    (the path is a working-tree root), a `Context` is made with that repository, the shared settings reloaded,
    the same invocation and `paths = vec![path]`, the current directory is set to the root, and
    the dialog runs.
  - Otherwise the path is skipped, and the final exit code is failure.
  The exit code is success only when every path ran and every run returned 0. The choice of which
  paths run is a pure function `fn roots_to_run(paths: &[PathBuf], root_of: impl Fn(&Path) ->
  Option<PathBuf>) -> (Vec<PathBuf>, bool)` (paths to run, any skipped), unit-tested. With one
  path or none, nothing changes.

## Divergences

Add to `docs/divergences.md`:

- **Name-clash and include-untracked questions** are shown in the dialog's notice bar, not in a
  message box, as the existing "Questions inside dialogs" row says. The include-untracked "Do not
  show again" check box sits in the notice bar.
- **Push and Pull with several paths** run only for working-tree roots. Upstream also runs them
  for a bare repository; KoopaGit's Push and Pull need a working tree, as with one path.

The "Questions inside dialogs" row stays as it is; the rows for Switch, Merge and Stash need no
other change.

## How the build checks it

Unit tests, in the modules named above:

- `progress.rs`: `shows` for every `When` variant with both results and every `Check` answer;
  `ends_ok`; `post_caption` for the new labels; `EndRules::default()` changes nothing.
- `refs.rs`: `switch_job` button sets for success and failure, with and without `--merge`, and
  that the "Checkout with merge" job has `--merge`, the "Has merge conflict" rule and no
  "Checkout with merge"; `tag_clash`; `clash_text`; `switch_to_new_branch`; `merge_job` button
  sets with and without git-svn, `--no-commit` and a local branch, and its notice; `opens_abort`;
  `remembered_answer` and `see_changes_key`.
- `reset.rs`: `reset_job` buttons for soft, mixed and hard, with and without submodules.
- `main.rs`: `roots_to_run` with two roots, a root and a sub-folder, and one path; `stashlist`
  is in `COMMANDS` with `Needs::Nothing`; `branch` and `tag` are `Needs::WorkingTreeOrBare`.

Tests against a real repository (temp dir, as `rebase.rs` tests do):

- `Check::Conflicts` after a conflicting `git merge`, `Check::OnBranch` after
  `git checkout --detach`, `Check::RefChanged` after `git stash push` with and without changes,
  `Check::Bisecting` after `git bisect start`.
- A `--merge` checkout that exits 0 with conflicts gives `ends_ok == false`.

The verification is the project's: `cargo fmt --all --check`, `cargo clippy --workspace
--all-targets --locked -- -D warnings` and `cargo test --workspace --locked`.

## To-dos

None.

## Decisions

### Decision 1: How do buttons depend on the repository after git ends?

- **New `When` variants with a `Check` enum, evaluated on the job's thread.** One place, testable,
  and the buttons show at once with the result.
- **The caller checks after `run` returns.** The window is already closed by then, so the buttons
  cannot show in it.
- **A closure per button.** Flexible, but `PostAction` is `Clone` and `Debug`, and a closure
  cannot be tested as data.

**Recommended:** new `When` variants with a `Check` enum.
**Chosen:** new `When` variants with a `Check` enum.
**Why:** upstream decides in a callback when git ends; a small enum of the four questions the
dialogs ask gives the same timing and keeps `PostAction` plain data.

### Decision 2: How does "Has merge conflict" turn a success into a failure?

- **An `EndRules::fail_if` check on the job.** The progress dialog applies it before the buttons.
- **Run a second git command in the job that fails on conflicts.** It would print an extra
  command line and exit code that upstream does not show.

**Recommended:** an `EndRules::fail_if` check.
**Chosen:** an `EndRules::fail_if` check.
**Why:** it matches upstream's `m_PostExecCallback`: the same output, one extra line, and the
failure buttons.

### Decision 3: How does "Checkout with merge" run the checkout again?

- **A `PostAction::job` holding a full Switch job with `--merge`.** The new window has the Switch
  buttons and the "Has merge conflict" rule.
- **A `PostAction::git` with the `--merge` command line.** The follow-up window would have no
  buttons and no conflict rule.
- **Launch `/command:switch` again.** The dialog opens again, and there is no command-line form
  for `--merge`.

**Recommended:** a `PostAction::job`.
**Chosen:** a `PostAction::job`.
**Why:** upstream calls `PerformSwitch` again with `bMerge = true`, which gives the full set of
buttons.

### Decision 4: How does Reset's "Retry" run the reset again?

- **`PostAction::rerun`: start the same job again in a new window.** The rerun has "Retry" too.
- **A `PostAction::git` with the reset command line.** A second failure would offer no Retry.

**Recommended:** `PostAction::rerun`.
**Chosen:** `PostAction::rerun`.
**Why:** upstream loops until the reset succeeds or the user stops; a job cannot hold itself, so
the window clones its own job when the button is clicked.

### Decision 5: Where do the Continue / Abort questions and the "Do not show again" box go?

- **In the dialog's notice bar, with an optional check box in `NoticeBar`.** As every other
  question inside a KoopaGit dialog.
- **A non-blocking message box over the dialog.** Closer to upstream's look, but against the
  existing divergence that puts questions inside dialogs in the notice bar.

**Recommended:** the notice bar.
**Chosen:** the notice bar.
**Why:** `docs/divergences.md` already settles that questions inside dialogs use the notice bar.
The Merge conflict box is shown by the progress window, which has no notice bar, so it uses the
non-blocking message box with a check box.

### Decision 6: What does `/command:stashlist` do?

- **As upstream: "Command not implemented", then About.** The name is known but has no command.
- **Open the RefLog on `refs/stash`.** What the issue's goal names, but upstream does not do it.

**Recommended:** as upstream.
**Chosen:** as upstream.
**Why:** the issue's notes say to check `Command.cpp` and follow it. Upstream's `CreateRawCommand`
has no case for `cmdStashList`, so it falls through to the default. The shell's "Stash List"
already opens the RefLog on `refs/stash`, so no menu entry loses anything.

### Decision 7: Which paths do Push and Pull run for when several are given?

- **Each given path that is a working-tree root, in order; the others are skipped and fail the
  exit code.** As upstream's loop.
- **The distinct roots of all given paths.** A sub-folder would count for its repository, which
  upstream does not do.

**Recommended:** each given path that is a working-tree root.
**Chosen:** each given path that is a working-tree root.
**Why:** it is upstream's rule. Bare repositories are left out, because KoopaGit's Push and Pull
already need a working tree; this is recorded as a divergence.

### Decision 8: Can Create Branch and Create Tag open a bare repository?

- **Yes: `branch` and `tag` accept a bare repository, and "Switch to new branch" is off there.**
- **No: keep requiring a working tree, and only disable the check box.** The check box could then
  never be disabled, so point 6 would change nothing.

**Recommended:** yes.
**Chosen:** yes.
**Why:** upstream's dialog disables "Switch to new branch" in a bare repository, so it opens
there, and the Log of a bare repository launches these commands.

### Decision 9: How is the Stash Pop answer remembered?

- **A check box "Do not show again" on the question; the key holds the button, 6 for Yes and 7
  for No.** As upstream's `ShowCheck` stores it under `StashPopShowChanges` and
  `StashPopShowConflictChanges`.
- **A plain boolean per key.** It cannot tell "not remembered" from "remembered No".

**Recommended:** the check box, with the key holding the button.
**Chosen:** the check box, with the key holding the button.
**Why:** it keeps upstream's meaning of the keys, and the Saved Data page already clears both.
The check box text is "Do not show again", the text KoopaGit's other remembered boxes use.
