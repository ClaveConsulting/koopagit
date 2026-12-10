# Sync and rebase-after-fetch: push hooks, up-to-date and fast-forward checks, remembered answers, pull.rebase, post buttons

Issue: #87

## Goal

Pull, Fetch, Sync, Push and Clone behave as TortoiseGit's `CAppUtils::DoFetch`, `DoPull`,
`RebaseAfterFetch`, `CSyncDlg::FetchComplete`, `CPushDlg::OnBnClickedOk` and `CloneCommand` do.

Sync

1. Push and Push tags in Sync run the pre-push and post-push hook scripts, as the Push dialog does.
2. Sync's "Fetch & Rebase" asks the "unchanged" and "fast-forward" questions before it opens
   Rebase, and its Merge answer runs `git merge --ff-only`. The Pull/Fetch dialog and Sync use one
   shared flow for this.

Rebase after fetch

3. The answers of the three questions can be remembered ("Don't show this message again"), under
   `OpenRebaseRemoteBranchEqualsHEAD`, `OpenRebaseRemoteBranchUnchanged` and
   `OpenRebaseRemoteBranchFastForwards`. A remembered answer is used without asking.
4. The "The remote branch has not changed" question exists.
5. A configured `pull.rebase` (or `branch.<name>.rebase`) starts the rebase on its own, with no
   questions. The value `merges` turns on "Preserve merges".
6. When the rebase finishes, the Rebase dialog offers "Show log", "Push...", "Send Mail..." and
   "Rebase...". The fetch's progress window keeps its own post buttons.

Pull and Fetch

7. Fetch, and a failed Pull, offer a "Reset" post button. It opens the Reset dialog on
   `remotes/<remote>/<branch>` of the current branch's tracking branch, with Hard selected.
8. When a pull fails with a conflict, a hint explains the conflict, and only "Resolve..." and
   "Commit..." are offered. When the window closes, KoopaGit asks "Do you want to see changes?"
   and opens Check for Modifications on Yes.
9. In a submodule whose branch tracks nothing, Remote Branch starts with the parent's
   `submodule.<name>.branch`.
10. Clone offers an "Explore to" post button.

Push

11. The "push all branches" question can be remembered (`PushAllBranches`). With
    `ShowBranchRevisionNumber` on, a push also runs `git rev-list --count --first-parent` on the
    pushed branch. The Arbitrary URL prefill already matches TortoiseGit; only the spec text that
    says otherwise is corrected.

The decisions (which question comes when, what is remembered, which value of `pull.rebase`
counts, which upstream to rebase onto) are pure functions in `koopagit-core` with unit tests.

## What is wrong today

Checked at commit e4b56b4, after #44 landed. Each point of the issue still holds.

- `crates/koopagit-dialogs/src/sync.rs:900-918` (`push`) runs `git push` with no hook script.
  `pull` (`:826-898`) opens `/command:rebase /upstream:<ref>` after "Fetch & Rebase" with no check.
- The checks live only in `pullfetch.rs:418-472` (`rebase_after_fetch`). They ask the up-to-date
  and fast-forward questions with no "don't ask again" box, and the "unchanged" question is
  missing. No code reads or writes the three `OpenRebase*` keys; only Settings > Saved Data lists
  them (`settings/pages.rs:117-121`).
- `pullfetch.rs:43-51` (`configured_rebase`) returns a bool, so `merges` does not turn on
  Preserve merges. It also counts `preserve` and `interactive`, which TortoiseGit does not. The
  Rebase dialog opens and waits for Start even when the config asked for the rebase.
- `pullfetch.rs:409` drops all post buttons of a fetch that rebases, and closes the window.
- The fetch post buttons (`pullfetch.rs:332-342`) have no "Reset". A failed pull has no "Reset"
  (`docs/divergences.md`: post buttons can only launch `/command:` or run git).
- A failed pull with `CONFLICT` shows Resolve and Commit, but also Pull and Stash Save, and no
  hint. Nothing asks to open Check for Modifications.
- `pullfetch.rs:96-101` starts Remote Branch with the tracked branch, else the current branch. The
  submodule case is missing.
- `clone.rs:163-171` offers Retry and Show log only.
- `push.rs:351-361` asks "Do you really want to push all local branches?" in the notice bar, with
  no way to remember the answer. `ShowBranchRevisionNumber` is a check box on Settings > Dialogs 1
  (`settings/pages.rs:529`) that nothing reads.
- `push.rs:121-127` fills the Arbitrary URL from a `git pull` or `git fetch` line. This is what
  `PushDlg.cpp:371-373` does. `docs/spec/spec-settings-remote.md:489` wrongly says "`git push`
  link".

## How TortoiseGit does it

`src/TortoiseProc/AppUtils.cpp` (`DoPull`, `Pull`, `RebaseAfterFetch`, `DoFetch`),
`SyncDlg.cpp` (`OnBnClickedButtonPull`, `FetchComplete`, `OnBnClickedButtonPush`, the push end),
`PullFetchDlg.cpp` (`OnInitDialog`, `Refresh`), `PushDlg.cpp:423-431`,
`Commands/CloneCommand.cpp`, `Utils/MiscUI/MessageBox.cpp`.

- **`pull.rebase`.** Only for Pull, and only on a branch (not a detached HEAD).
  `branch.<cur>.rebase` wins over `pull.rebase` when it is set at all. A git boolean true turns
  rebase on. The value `merges` turns it on with Preserve merges. Anything else, `preserve` and
  `interactive` included, leaves it off. The Pull dialog then locks "Launch Rebase After Fetch"
  on, and `DoFetch` gets `runRebase = 2`. The checkbox alone gives `runRebase = 1`, and Fetch
  always gives 1.
- **The upstream.** For a URL it is `FETCH_HEAD`. For a named remote it is
  `remotes/<remote>/<branch>`. When the branch was cleared, it is the current branch's tracked
  branch, if that branch tracks this remote. Otherwise it is empty. Its hash is read before the
  fetch.
- **`DoFetch` after a successful fetch** (`m_PostExecCallback`, which runs before the progress
  window shows its post buttons). With `runRebase == 1`:
  1. When HEAD equals the upstream, or the upstream is an ancestor of HEAD:
     "Current branch is up to date or newer than the fetched branch. Open rebase anyway?"
     Yes/No, No is the default, key `OpenRebaseRemoteBranchEqualsHEAD`. No stops.
  2. When the upstream's hash is unchanged by the fetch, equals HEAD, and was known before:
     "The remote branch has not changed.\n\nOpen the rebase dialog anyway?" Yes/No, No is the
     default, key `OpenRebaseRemoteBranchUnchanged`. No stops.
  3. When HEAD is an ancestor of the upstream (a fast-forward):
     "The fetched branch fast-forwards upon the current branch.\n\nMerge or open the rebase dialog
     anyway?" with "&Merge", "&Rebase" and "A&bort", Rebase is the default, key
     `OpenRebaseRemoteBranchFastForwards`. Merge runs `git.exe merge --ff-only -- <upstream>` in a
     progress window that closes when there are no errors. On failure with conflicts it offers
     "Resolve", which runs `/command:commit`. Abort stops.
  4. Otherwise, or on Rebase, `RebaseAfterFetch(upstream, runRebase, preserveMerges)`.

  With `runRebase == 2` it goes straight to step 4.
- **`CSyncDlg::FetchComplete`.** With `pull.rebase` set (Pull entry, `m_iPullRebase` 1 or 2), it
  calls `RebaseAfterFetch(upstream, 2, m_iPullRebase == 2)`. Sync's Pull then also refuses an
  empty Remote Branch: "You asked to pull, but did not specify a remote branch." For "Fetch &
  Rebase" there is no up-to-date question. The unchanged question comes when the upstream's hash
  is unchanged and was known (HEAD is not compared). On No, Sync shows the In Commits of the
  upstream. Then the fast-forward question comes, and Merge runs the same progress window. The
  rebase opens without autostart.
- **`RebaseAfterFetch`.** It opens the Rebase dialog with `m_Upstream`, `m_bRebaseAutoStart =
  (rebase == 2)` and `m_bPreserveMerges`. The post buttons are `IDS_MENULOG`, `IDS_MENUPUSH`,
  `IDS_MENUDESSENDMAIL` and `IDS_MENUREBASE`. They run `/command:log`, the Push dialog,
  `git.exe format-patch -o <workdir> --end-of-options <upstream>..<branch>` and then Send Mail
  with the files it wrote, and the Rebase dialog again.
- **`CMessageBox::ShowCheck`.** It saves the answer only when the box is ticked. A Yes/No box
  stores `IDYES` (6) or `IDNO` (7). A box with its own buttons stores 1, 2 or 3. When a value
  exists, the box is not shown and the stored value is the answer. The check box reads "&Don't
  show this message again".
- **The fetch post buttons.** On failure: "Retry", and "Show log" when all remotes were fetched. On
  success: "Show log", "Reset", "Fetch...", "Rebase..." (only when no rebase was asked and the
  repository is not bare) and "Switch/Checkout...". "Reset" calls `GitReset(tracked upstream, 2)`.
  `DoPull`'s failure list has the same "Reset".
- **`DoPull` on conflicts.** When git fails and the work tree has conflicts, it shows the hint
  `IDS_NEED_TO_RESOLVE_CONFLICTS_HINT` once, with the check box and key
  `MergeConflictsNeedsCommit`. Then it offers only "Resolve" and "Commit". After the progress
  window closes with OK, when git exited with 1 and the output contains `CONFLICT`, it asks
  "Do you want to see changes?" (Yes/No, no key). Yes runs `/command:repostatus`.
- **Sync push hooks.** Before the push, the pre-push hook runs. When it fails, a task dialog shows
  "Hook script failed" and "The hook script returned an error:\n<error>", with "Abort" (the
  default) and "Proceed anyway". When the push ends, with or without success, the post-push hook
  runs. Its failure is shown as an error.
- **Submodule Remote Branch.** When the work tree is a submodule registered in its parent, the
  parent's `git_submodule_branch` of this path is the second choice, after the tracked branch.
- **Push all branches.** `ShowCheck(..., MB_DEFBUTTON2 | MB_YESNO, L"PushAllBranches")`. On No
  with the box ticked, it stores `IDYES` anyway and returns. So a ticked box always means "push all
  branches without asking" from then on.
- **`ShowBranchRevisionNumber`** (default off). When it is on and not all branches are pushed,
  each push command is followed by
  `git.exe rev-list --count --first-parent --end-of-options <local> --`.
- **Clone** offers "Explore to" after a successful clone. It calls `CAppUtils::ExploreTo` on the
  new directory.

## Design

### Pure decisions (`koopagit-core`, new module `afterfetch.rs`)

No git, no settings and no UI. Every function has unit tests.

- **`pull_rebase(branch_value: Option<&str>, pull_value: Option<&str>, detached: bool) ->
  PullRebase`**, with `PullRebase::{Off, On, Merges}`. A detached HEAD gives `Off`. A set
  `branch_value` decides alone, and `pull_value` counts only when `branch_value` is `None`.
  `merges` gives `Merges`. A git boolean true (`true`, `yes`, `on`, `1`, any case, and an empty
  value) gives `On`. Anything else gives `Off`.
- **`after_fetch_upstream(remote: &str, is_named: bool, branch: &str, tracked: Option<(&str,
  &str)>) -> Option<String>`.** A URL gives `FETCH_HEAD`. A named remote with a branch gives
  `remotes/<remote>/<branch>`. A named remote without a branch gives
  `remotes/<remote>/<tracked branch>` when the tracked remote is the same remote, and `None`
  otherwise.
- **The flow.** `Checks::{PullFetch, Sync, None}` says which checks run. `Facts` holds the
  upstream (`Option<String>`), HEAD's hash, the upstream's hash before and after the fetch, and
  two ancestry results: "the upstream is an ancestor of HEAD (or equal)" and "HEAD is an ancestor
  of the upstream (or equal)". `Question::{UpToDate, Unchanged, FastForward}` knows its key,
  text, buttons and default button, as listed under "How TortoiseGit does it". A step function
  takes the checks, the facts and the answers given so far, and returns
  `Step::{Ask(Question), Merge, Rebase, Stop, ShowIncoming}`:
  - With no upstream, or `Checks::None`: `Rebase`.
  - `Checks::PullFetch`: up-to-date, then unchanged (unchanged, equal to HEAD, known before),
    then fast-forward, then `Rebase`, as in `DoFetch`. No on either Yes/No question gives
    `Stop`.
  - `Checks::Sync`: unchanged (unchanged and known before), then fast-forward, then `Rebase`. No
    on unchanged gives `ShowIncoming`.
  - Fast-forward: Merge gives `Merge`, Rebase goes on, Abort gives `Stop`.
  - A closed box (no answer) counts as No, or as Abort for the fast-forward question.
- **Stored answers.** `stored_answer(question, value: u32) -> Option<Answer>` maps 6 to Yes and
  7 to No for the Yes/No questions, and 1, 2, 3 to Merge, Rebase, Abort. Other values (and 0,
  meaning "not stored") give `None`. `stored_value(question, answer) -> u32` is the reverse. The
  values match TortoiseGit's, so the keys and values are the ones upstream writes.
- **Push all branches.** `push_all_branches_stored(value) -> bool` is true for 6.
  `push_all_branches_store(checked, answer) -> Option<u32>` gives `Some(6)` when the box is ticked,
  whatever the answer, and `None` otherwise.
- **Submodule branch.** `submodule_name_for_path(entries, path) -> Option<&str>` finds the
  submodule whose `submodule.<name>.path` equals the work tree's path relative to the parent, in
  the list `git config --list -z` gives.
- **Push commands.** The function that builds Push's command lines takes `show_revision_number`.
  When it is true and not all branches are pushed, it adds
  `rev-list --count --first-parent --end-of-options <local> --` after each push command. It adds
  nothing when Local is empty, because `rev-list` of an empty name fails after a successful
  remote delete.

### A remembered-answer message box (`koopagit-dialogs`, `msgbox.rs`)

- **`ask_async_with_check(title, text, buttons, default, check, on_answer)`.** It is the
  non-blocking form of `ask_with_check`, for use inside a running event loop. `on_answer` gets the
  button and the check box state.
- **`ask_remembered(key, question parts, on_answer)`.** It reads `Settings` DWORD `<key>` (root
  level, as `DaemonNoSecurityWarning` is). With a stored answer, it calls `on_answer` at once
  without a box. Otherwise it shows the box with "&Don't show this message again" and stores the
  answer when the box is ticked. The three `OpenRebase*` questions and `MergeConflictsNeedsCommit`
  use it.

### The shared after-fetch flow (`koopagit-dialogs`, new `afterfetch.rs`)

`afterfetch::run(AfterFetch { workdir, upstream, old_hash, checks, autostart, preserve_merges },
on_end)` must be called inside a running event loop. It reads HEAD, the upstream's new hash and
the two ancestry results with `Repo::is_ancestor`. Then it walks the pure steps:

- `Ask(q)`: `ask_remembered` with the question's key, then the next step.
- `Merge`: a non-blocking progress window (`progress::start`) titled "Merge" runs
  `merge --ff-only -- <upstream>`. It closes when there are no errors. On a failure whose output
  holds `CONFLICT`, it offers "Resolve...", which launches `/command:commit`, as upstream does.
- `Rebase`: it launches `/command:rebase` with `/upstream:<ref>` (left out when there is no
  upstream), `/afterfetch`, and `/autostart` and `/preservemerges` when asked.
- `Stop` and `ShowIncoming` end the flow.

`on_end` gets the last step, so Sync can react. Both dialogs call this flow. Nothing else in
KoopaGit decides these questions. `pullfetch.rs`'s `rebase_after_fetch` is removed.

### Pull and Fetch (`pullfetch.rs`)

- `configured_rebase` is replaced by `pull_rebase(...)`. `On` and `Merges` lock the checkbox on
  for Pull, as today. They give `Checks::None`, autostart, and Preserve merges for `Merges`. The
  checkbox alone, and every Fetch, give `Checks::PullFetch` without autostart.
- The upstream comes from `after_fetch_upstream` with the branch as sent to git (after clearing).
  Its hash is read before the fetch starts.
- A fetch that rebases keeps the fetch post buttons and the normal window closing
  (`CloseOnEnd::Manual`, as a plain fetch). The list loses only "Rebase...".
- The progress window gets a blocking run that also calls a callback in its event loop when git
  has exited, before the post buttons show (`progress::run_then(job, on_done)`, built on the
  existing `start_inner(job, Some(cb))`). The callback gets the success flag and the output text. On success with a rebase, the callback starts
  `afterfetch::run`. The progress window stays open beside the questions and the Rebase window.
- **A post button that runs code in the process.** `PostAction` gets a third kind beside
  "launch a command" and "run git": `Local(LocalAction)`, with `LocalAction::{Reset { rev,
  reset_type }, ExploreTo(path)}`. It is plain data (`Clone`, `Debug`, `Send`). Clicking it runs
  the action in the progress window's event loop, then hides the window as other post buttons do.
  `Reset` calls `reset::show`, which gets a preselected reset type. `ExploreTo` calls
  `osopen::explore_to`.
- **Fetch success list:** "Show log", "Reset", "Fetch...", "Rebase..." (no rebase asked and not
  bare), "Switch/Checkout...". "Reset" uses `remotes/<remote>/<branch>` of the current branch's
  tracking branch (empty when none) with type Hard.
- **Pull failure list.** It is "Pull...", "Stash Save..." and "Reset" (the same Reset) when the
  output has no `CONFLICT`. With `CONFLICT` it is only "Resolve..." and "Commit...". A new
  `When::FailureWithout(&'static str)` selects the first group.
- **Conflict hint.** When a pull fails with `CONFLICT` in its output, the `run_then` callback
  shows the hint text below with `ask_remembered`, key `MergeConflictsNeedsCommit`, button "OK".
  The text is "While merging, i.e. integrating changes of another (remote) branch into your local
  branch, a conflict in at least one file occurred. This means that you need to resolve this
  manually (i.e., you need to integrate your changes into a file which was also modified on
  another branch).\n\nAfter resolving all files, you need to perform a commit in order to complete
  the merge.\n\nIf you want to abort the merge, do a hard reset on HEAD or select abort merge on
  the context menu.\n\nSee help for more information."
- **"Do you want to see changes?"** The blocking run reports whether a post button closed the
  window. When the window closed some other way, the pull failed, and the output holds
  `CONFLICT`, Pull asks this with a blocking message box (Yes/No, no key). By then no event loop
  is running. Yes launches `/command:repostatus`.
- **Submodule default.** When the current branch tracks nothing, and the work tree is a
  submodule registered in its parent, the parent's `submodule.<name>.branch` goes first in Remote
  Branch, before the current branch name. The parent is the repository `Repo::discover_as_file`
  finds from the work tree. The parent's own config wins over its `.gitmodules`.

### Sync (`sync.rs`)

- **Push hooks.** Push and Push tags run the pre-push hook on a worker thread while the dialog
  shows its running state. When the hook fails, Sync asks "Hook script failed\n<error>" with
  "Abort" (the default) and "Proceed anyway". This is the text of `hookrun::pre_push_or_ask`,
  shown with `msgbox::ask_async_default`. Proceed runs the push. When the push ends, with or
  without success and unless aborted, the post-push hook runs on a worker. Its failure is shown in
  a non-blocking error box. `hookrun` gets a form of `post_push` that returns the error text
  instead of showing it.
- **The upstream** keeps Sync's own rule, as `FetchComplete` has it: `remotes/<url>/<branch>`
  for a named remote with a Remote Branch, else `FETCH_HEAD`. Sync does not use
  `after_fetch_upstream`.
- **Fetch & Rebase.** Before the fetch, Sync reads the upstream's hash when the fetch refspec
  writes `remotes/<url>/<branch>`, as `m_oldRemoteHash` is read. After a successful fetch it runs
  `afterfetch::run` with `Checks::Sync`. On `ShowIncoming` it switches to the In Commits tab.
  After `Merge` it refreshes when the merge window's git ends.
- **Pull with `pull.rebase`.** The value comes from `pull_rebase(...)`. When it is `On` or
  `Merges`, an empty Remote Branch shows "You asked to pull, but did not specify a remote
  branch." and nothing runs. Otherwise the fetch runs as today, then `afterfetch::run` with
  `Checks::None`, autostart, and Preserve merges for `Merges`.

### Rebase dialog (`rebase.rs`, `koopagit-proc/src/cli.rs`)

`/command:rebase` gets three switches. TortoiseGit has none of them, because it opens the dialog
in the same process.

- `/autostart` presses Start once, as soon as the first commit list has loaded and Start is
  enabled. When Start is not enabled then, nothing happens.
- `/preservemerges` checks "Preserve merges" when the dialog opens.
- `/afterfetch` makes the finished notice offer "Show log", "Push...", "Send Mail..." and
  "Rebase..." where it offers "Show Log" and "Push" today:
  - "Show log" launches `/command:log`.
  - "Push..." launches `/command:push`.
  - "Send Mail..." runs `git format-patch -o <workdir> --end-of-options <upstream>..<branch>`
    with the dialog's chosen upstream and branch. It hands the files to Send Mail as
    `export.rs` does (`format_patch_files`, a `/pathfile:` with `/deletepathfile`). A git error
    shows in the notice.
  - "Rebase..." launches `/command:rebase` again with the same upstream and switches, then
    closes.

### Push (`push.rs`)

- The "push all branches" question becomes a non-blocking message box with the check box (Yes/No,
  No is the default). It replaces the notice-bar question. A stored 6 under `PushAllBranches`
  skips it. A ticked box stores 6.
- `ShowBranchRevisionNumber` (`Settings`, default off) is passed to the push command builder. The
  Settings check box stays where it is.
- The Arbitrary URL prefill does not change.

### Clone (`clone.rs`)

On success the post buttons are "Show log", then "Explore to" (`LocalAction::ExploreTo(<new
directory>)`).

### Documentation

- `docs/divergences.md`, remote operations:
  - The "Pull Merge unrelated histories and Reset" line now names only "Merge unrelated
    histories". A retry from the post button would run without the pull's own post buttons and
    conflict handling.
  - The "Launch Rebase After Fetch" line says that the Rebase dialog opens as
    `/command:rebase /upstream:<ref> /afterfetch [/autostart] [/preservemerges]`. It opens beside
    the fetch's progress window, and that window shows its post buttons at once.
  - New line: the after-fetch questions, the conflict hint and "push all branches" are
    non-blocking message boxes.
  - New line: with `ShowBranchRevisionNumber`, a push with an empty Local runs no `rev-list`.
- `docs/spec/spec-settings-remote.md`:
  - §2.1: the Arbitrary URL prefills from a `git pull` or `git fetch` link.
  - §2.4: Sync's Fetch & Rebase asks the unchanged question (hash unchanged, HEAD not compared)
    and the fast-forward question, with no up-to-date question.

### Tests

- `koopagit-core`, `afterfetch.rs`:
  - `pull_rebase` for each value. This covers branch over pull, an unset branch value, `merges`,
    the boolean spellings, `preserve`, `interactive`, `false` and a detached HEAD.
  - `after_fetch_upstream` for a URL, a named remote with a branch, a cleared branch with matching
    tracking, and other tracking.
  - The step function for each path. For `PullFetch`: HEAD equal to the upstream (all three
    questions in order), upstream behind HEAD, a fast-forward, a diverged branch (straight to
    `Rebase`), and No or Abort at each question. For `Sync`: unchanged then No (`ShowIncoming`),
    and no up-to-date question. Also `None`, a missing upstream, and a closed box.
  - Stored values both ways, unknown values, and both push-all functions.
  - `submodule_name_for_path`.
  - The push command builder with and without `show_revision_number`, for all branches and for an
    empty Local.
- `koopagit-dialogs`, with temporary repositories (the existing fixtures):
  - The fetch post-button list for success and failure, with and without a rebase.
  - The pull failure list with and without `CONFLICT`.
  - The submodule default Remote Branch.
  - The rebase launcher arguments the flow builds for each case.

## Out of scope

- The Export dialog's "Explore to" post button stays a divergence. The new in-process post button
  would allow it, but the issue does not ask for it.
- `/command:rebase` without `/afterfetch` keeps "Show Log" and "Push" as today. Upstream offers
  "Show Log" and "Restart Rebase" there.
- What `ShowBranchRevisionNumber` does in the Log dialog.

## To-dos

None.

## Decisions

### Decision 1: Does Sync run the same checks as the Pull/Fetch dialog?

- **TortoiseGit's two variants in one shared flow.** The Pull/Fetch dialog asks up-to-date,
  unchanged (also equal to HEAD) and fast-forward. Sync asks unchanged (hash only) and
  fast-forward. The flow takes the variant as an input.
- **The Pull/Fetch dialog's three checks everywhere,** as the issue's wording reads.

**Recommended:** TortoiseGit's two variants in one shared flow.
**Chosen:** TortoiseGit's two variants in one shared flow.
**Why:** `CSyncDlg::FetchComplete` has no up-to-date question and a looser unchanged test. The
north star is parity. One function still decides both, which is what the issue asks for.

### Decision 2: How does the Rebase dialog learn autostart, Preserve merges and its post buttons?

- **New switches on `/command:rebase`** (`/autostart`, `/preservemerges`, `/afterfetch`). The
  dialog stays its own process, as it is today.
- **Open the Rebase dialog in the same process** as the fetch.

**Recommended:** new switches on `/command:rebase`.
**Chosen:** new switches on `/command:rebase`.
**Why:** Sync and the progress window already run an event loop, and Slint cannot nest a modal
dialog (`docs/divergences.md`). The launch is already a recorded divergence. Three switches extend
it without a second way to open Rebase.

### Decision 3: Where do the after-fetch questions run in Pull/Fetch?

- **Inside the progress window's event loop, when git exits.** The questions are non-blocking
  message boxes. The window keeps its post buttons.
- **After the progress window closes,** as today, with blocking boxes. The window closes on its
  own after a successful fetch.

**Recommended:** inside the progress window's event loop.
**Chosen:** inside the progress window's event loop.
**Why:** upstream runs them from `m_PostExecCallback` and keeps the fetch's post buttons. Item 6
asks for the buttons, and Sync needs the same non-blocking flow anyway.

### Decision 4: How do Reset and Explore to work as post buttons?

- **A third post-button kind that runs a small action in the process** (`LocalAction::Reset`,
  `LocalAction::ExploreTo`).
- **A new KoopaGit-only `/command:reset`.**

**Recommended:** a third post-button kind.
**Chosen:** a third post-button kind.
**Why:** the Reset dialog already opens non-blocking inside another dialog's event loop
(`reset::show`). A new command name would add launcher surface TortoiseGit does not have.

### Decision 5: Does Pull also get "Reset" and "Merge unrelated histories"?

- **"Reset" only.** It uses the same post button as Fetch. "Merge unrelated histories" stays a
  recorded divergence.
- **Both.** "Merge unrelated histories" as a git post button that reruns the pull with
  `--allow-unrelated-histories`.
- **Neither,** as the divergence says today.

**Recommended:** "Reset" only.
**Chosen:** "Reset" only.
**Why:** the issue says to add them when a clean way exists. Reset now has one. A git post button
runs in a window with no post buttons, so a rerun pull would lose its conflict hint, Resolve and
Commit.

### Decision 6: How is a remembered answer stored?

- **TortoiseGit's values under TortoiseGit's key names:** 6 or 7 for Yes/No, and 1 to 3 for
  custom buttons, as a root-level DWORD in KoopaGit's settings.
- **A KoopaGit-only boolean "skip" plus the answer.**

**Recommended:** TortoiseGit's values under TortoiseGit's key names.
**Chosen:** TortoiseGit's values under TortoiseGit's key names.
**Why:** settings keys keep their upstream names (CLAUDE.md). Saved Data > "Stored decisions"
already clears these exact keys.

### Decision 7: What does "push all branches" remember when the answer is No?

- **Store Yes whenever the box is ticked,** as `PushDlg.cpp:426-430` does.
- **Store the answer given.**

**Recommended:** store Yes whenever the box is ticked.
**Chosen:** store Yes whenever the box is ticked.
**Why:** parity. Storing No would block "Push all branches" for good, with no way back except
Saved Data.

### Decision 8: Which `pull.rebase` values count?

- **TortoiseGit's:** a git boolean true, or `merges`. `preserve` and `interactive` count as off.
- **Today's KoopaGit rule,** which also counts `preserve` and `interactive`.

**Recommended:** TortoiseGit's.
**Chosen:** TortoiseGit's.
**Why:** parity. `preserve` is gone from current git, and `interactive` has no meaning for
TortoiseGit's Rebase dialog.

### Decision 9: Is `ShowBranchRevisionNumber` implemented or hidden?

- **Implemented** for Push: the `rev-list --count` step, with no step for an empty Local.
- **Hidden** from Settings > Dialogs 1.

**Recommended:** implemented.
**Chosen:** implemented.
**Why:** it is one extra command line in an existing builder. Hiding a TortoiseGit setting is a
divergence that needs a reason, and there is none.

### Decision 10: Where do Sync's push hooks run?

- **On a worker thread,** with the question and the error in non-blocking boxes.
- **On the UI thread,** as upstream does.

**Recommended:** on a worker thread.
**Chosen:** on a worker thread.
**Why:** a slow hook script would freeze the Sync window. #44 moved Sync's other slow work off the
UI thread for the same reason. The order and the questions stay upstream's.
