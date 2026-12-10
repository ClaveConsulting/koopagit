# Ref and branch picker buttons in Push, Pull/Fetch, Sync, Rebase, Request Pull and Commit Is On Refs

Issue: #86

## Goal

Six dialogs get the browse buttons TortoiseGit has next to their ref fields. Each button opens
an existing picker process (Browse References, Log or RefLog) and fills the field when the
picker closes with OK. The dialog stays usable while the picker is open.

1. **Push**: a menu button next to Local with the entries "Reference Browser", "Log" and
   "RefLog", and a `...` button next to Remote that picks a remote branch.
2. **Pull/Fetch**: a `...` button next to Remote Branch that picks a remote branch.
3. **Sync**: a `...` button next to Local Branch and one next to Remote Branch.
4. **Rebase**: a `...` button next to Upstream.
5. **Request Pull**: a `...` button next to Start that opens the Log picker.
6. **Commit Is On Refs**: a menu button next to the commit field with the entries "Reference
   Browser", "Log" and "RefLog".

Every new button is a tab stop. Space and Enter press it. A menu button opens its drop-down when
it is pressed, and also on F4. Each dialog has a keyboard test in `crates/koopagit-dialogs/tests/`.

## What is missing today

Line numbers are from commit 3b10ff5.

- `crates/koopagit-ui/ui/push.slint:96-117`: Local and Remote are two editable combos with no
  button.
- `crates/koopagit-ui/ui/pullfetch.slint:119-128`: Remote Branch is an editable combo with no
  button.
- `crates/koopagit-ui/ui/sync.slint:173-190`: Local Branch is a drop-down list and Remote Branch
  an editable combo, with no buttons.
- `crates/koopagit-ui/ui/rebase.slint:167-198`: Branch and Upstream are drop-down lists with no
  button.
- `crates/koopagit-ui/ui/subadd.slint:112-116`: Request Pull's Start is an editable combo with
  no button.
- `crates/koopagit-ui/ui/extras.slint:276-284`: Commit Is On Refs has a plain commit edit, and
  `docs/divergences.md:193` says "Commit is typed".

What exists and is reused:

- `crate::pick::launcher_picker` (`crates/koopagit-dialogs/src/pick.rs:62`) runs
  `/command:refbrowse`, `/command:log` or `/command:reflog` with `/outfile:<tmp>` as a separate
  process. It calls back on the UI thread with the first line of the file, and does not call
  back when the picker closes with Cancel. Browse References writes the full ref name
  (`refs/heads/main`). Log and RefLog write a full SHA-1. File Diff (`filediff.rs:620-660`) and
  Format Patch (`export.rs:302-357`) use it.
- The drop-down of a menu button, `KeyMenu` (`crates/koopagit-ui/ui/remote_widgets.slint:341`),
  used by File Diff, Sync and Rebase. It handles the mouse, Up/Down with Enter or Space, and
  Escape.
- `strip_ref_name` (`crates/koopagit-dialogs/src/menus/refbrowse.rs:88`): removes `refs/heads/`,
  or else `refs/`.
- The pick kinds `PICK_HEAD` (1), `PICK_TAG` (2) and `PICK_REMOTE` (4) in
  `crates/koopagit-dialogs/src/refbrowse.rs:117-122`, passed as `/pickkind:<bits>`.

## How TortoiseGit does it

Read from `src/TortoiseProc/` on TortoiseGit `master`.

- `CBrowseRefsDlg::PickRef(returnAsHash, initialRef, kind)` opens Browse References in pick mode
  at `initialRef` (`HEAD` when empty) and returns the full ref name. `PickRefForCombo(combo,
  kind, useShortName = gPickRef_Head)` calls it with the combo's selected entry, shortens a
  local branch to its short name, then `CGit::StripRefName` removes `refs/heads/` or else
  `refs/`. It adds the result to the combo and selects it.
- **Push, Local** (`PushDlg.cpp`, `OnBnClickedButtonBrowseSourceBranch`): a `CMenuButton`
  (`m_BrowseLocalRef`) with `m_bRightArrow = TRUE`, `m_bDefaultClick = FALSE` and
  `m_bShowCurrentItem = FALSE`. So the button is a small arrow with no caption, and pressing it
  always opens the drop-down. The entries are `IDS_REFBROWSE` "Reference Browser", `IDS_LOG`
  "Log" and `IDS_REFLOG` "RefLog". Nothing remembers the last entry.
  - Reference Browser: `PickRefForCombo(m_BranchSource, gPickRef_Head | gPickRef_Tag)`.
  - Log: the Log in select mode at the Local text (`SetParams(..., revision, revision, 0)`),
    without working tree changes. The selected hash goes into Local.
  - RefLog: the RefLog's selected hash goes into Local.
  - Each pick then runs `OnCbnSelchangeBranchSource`, which re-derives the push remote and the
    remote branch (`GetRemoteBranch`).
- **Push, Remote `...`** (`OnBnClickedButtonBrowseDestBranch`): `PickRef(false,
  "<remote>/<remote branch>", gPickRef_Remote)`. A Cancel returns. The pick has `refs/remotes/`
  removed and is split at the first `/`. The remote is selected in the Remote list when the list
  holds it, and the branch is added to Remote Branch and selected. The radio buttons do not
  change.
- **Pull/Fetch `...`** (`PullFetchDlg.cpp`, `OnBnClickedButtonBrowseRef`): opens
  `CSelectRemoteRefDlg` for the selected remote or the arbitrary URL. That dialog lists the
  branches the remote reports, and the chosen branch name is added to Remote Branch. The remote
  does not change. The button is disabled when a Fetch uses a named remote with
  `NamedRemoteFetchAll`.
- **Sync** (`SyncDlg.cpp` with its base `CBranchCombox`): `...` next to Local Branch and next
  to Remote Branch (`IDC_BUTTON_LOCAL_BRANCH`, `IDC_BUTTON_REMOTE_BRANCH`), both handled in
  `CBranchCombox`. The Local one picks a local branch with `PickRefForCombo(...,
  gPickRef_Head)`. The Remote one picks a remote branch like Push's `...` and puts the remote and
  the branch into Remote URL and Remote Branch. Both then refresh the In and Out lists.
- **Rebase** (`RebaseDlg.cpp`, `OnBnClickedButtonBrowse`): `...` next to Upstream (rc
  `IDC_BUTTON_BROWSE`) runs `PickRefForCombo(m_UpstreamCtrl)` (all kinds) and then
  `OnCbnSelchangeUpstream`, which reloads the commit list. Branch has no browse button. The
  button is disabled in cherry-pick mode and outside the choose-commits stage.
- **Request Pull** (`RequestPullDlg.cpp`, `OnBnClickedButtonLocalBranch`): `...` next to Start
  opens the Log in single-selection select mode at the Start text. The selected hash goes into
  Start.
- **Commit Is On Refs** (`CommitIsOnRefsDlg.cpp`, `OnBnClickedSelRevBtn`): a `CMenuButton`
  (`IDC_SELREF`) set up like Push's, with the same three entries. Reference Browser is
  `PickRef()` with no arguments: it starts at `HEAD`, lists all kinds, and the full ref name
  goes into the commit edit unchanged. Log and RefLog write the selected hash. After a pick the
  commit edit gets the focus and the refs are computed again.
- `CMenuButton` keys (`src/Utils/MiscUI/MenuButton.cpp:136-158`, `docs/spec/spec-keyboard.md`
  §0): Enter or Space click the button, and F4 opens the drop-down.

## Design

### A shared picker menu button (`koopagit-ui`, `remote_widgets.slint`)

A new exported component `PickMenuButton` next to `KeyMenu`:

```slint
export component PickMenuButton {
    in property <[string]> entries: ["Reference Browser", "Log", "RefLog"];
    in property <bool> enabled: true;
    // An entry was chosen from the drop-down.
    callback picked(int);
}
```

- It is one Button, 28 px wide, with the text `▸` (TortoiseGit's right arrow) and no mnemonic.
- A click, Space or Enter on it opens the drop-down. F4 while it has the focus also opens it.
  This is `CMenuButton` with `m_bDefaultClick = FALSE`: no entry runs without the menu.
- The drop-down is a `KeyMenu` with the entries, no mnemonics (`keys: ["", "", ""]`) and
  `item-width: 240px`, placed under the button. Choosing an entry calls `picked(i)`. Escape
  closes the drop-down and calls nothing.
- It is a tab stop. When `enabled` is false it is skipped by Tab and does nothing.

File Diff keeps its own revision buttons. TortoiseGit's File Diff shows the current entry on its
button and runs it on a click, which is a different shape from this one.

The `...` buttons are plain `Button { text: "..."; width: 32px; }` with no mnemonic, as
TortoiseGit's have none. They are tab stops, and Space or Enter press them.

### Pure helpers (`koopagit-dialogs`, `pick.rs`)

The conversions from a picker's output to a field's text are pure functions with unit tests:

- `combo_text(full: &str) -> String`: `PickRefForCombo`'s result with the default
  `useShortName`. `refs/heads/x` becomes `x`, and any other `refs/` prefix is removed
  (`refs/remotes/origin/main` becomes `remotes/origin/main`, `refs/tags/v1` becomes `tags/v1`).
  A tag picked in Push stays `tags/v1`, because Push's `useShortName` is the default too. It
  calls the existing `strip_ref_name`, so the rule exists once.
- `split_remote_ref(full: &str) -> Option<(String, String)>`: for
  `refs/remotes/<remote>/<branch>` it returns `(<remote>, <branch>)`, split at the first `/`
  after `refs/remotes/`. Anything else, including `refs/remotes/<remote>` with no branch, returns
  `None`, and the caller ignores the pick.
- `select_or_add(items: &mut Vec<String>, text: &str) -> usize`: the index of `text` in `items`,
  after appending it when it is missing. Rebase and Sync use it for their drop-down lists.

Each dialog builds its `Invocation` in its own file, as File Diff and Format Patch do today.
Every picker gets the work tree as its path.

### Push (`push.slint`, `push.rs`)

- Local row: `Local:` label, the Local combo, then a `PickMenuButton`, enabled when "Push all
  branches" is unchecked (as the combo is).
- Remote row: `Remote:` label, the Remote Branch combo, then a `...` Button, enabled when "Push
  all branches" is unchecked.
- New callbacks: `pick-local(int)` from the menu button's `picked`, and `pick-remote-branch()`.
- `pick-local(0)` runs `refbrowse` with `/rev:<Local text, or HEAD when empty>` and
  `/pickkind:3` (`PICK_HEAD | PICK_TAG`). The pick goes through `combo_text`.
- `pick-local(1)` runs `log`; when Local is not empty, with `/range:<Local>` and `/rev:<Local>`,
  as Format Patch does. The SHA-1 goes into Local as written.
- `pick-local(2)` runs `reflog`. The SHA-1 goes into Local as written.
- After each pick, Local gets the text and `local-changed` is invoked, the same path as choosing
  a Local entry from the combo. `local-changed` has no handler today. This item does not add one
  (see Out of scope).
- `pick-remote-branch()` runs `refbrowse` with `/rev:<remote>/<Remote Branch text>` and
  `/pickkind:4` (`PICK_REMOTE`). `<remote>` is the selected remote, or the first remote when
  "- all -" is selected. With a pick, `split_remote_ref` gives the remote and the branch. The
  remote is selected in the Remote list when the list holds it, and otherwise the selection
  stays. Remote Branch gets the branch. The radio buttons and the Remote Branch items do not
  change.
- A pick that arrives while "Push all branches" is checked is ignored, as is one that arrives
  after OK started the push (the dialog is hidden then).

### Pull/Fetch (`pullfetch.slint`, `pullfetch.rs`)

- Remote Branch row: label, combo, then a `...` Button. It is enabled exactly when the combo is
  (`remote-branch-enabled`). So a Fetch from a named remote with `NamedRemoteFetchAll` disables
  both, as TortoiseGit does.
- New callback `pick-remote-branch()`. It runs `refbrowse` with `/pickkind:4` and
  `/rev:refs/remotes/<remote>/<Remote Branch text>`, or `/rev:refs/remotes/<remote>` when Remote
  Branch is empty. With the Remote radio, `<remote>` is the selected remote. With the Arbitrary
  URL radio, it is the selected remote too, since Browse References lists only the local
  remote-tracking branches.
- With a pick, `split_remote_ref` gives the remote and the branch. Remote Branch gets the branch.
  With the Remote radio, the picked remote is also selected in the Remote list when the list holds
  it, and `remote-changed` is invoked so the Tags and Prune defaults follow it. With the Arbitrary
  URL radio, only Remote Branch changes.
- A pick that arrives while `remote-branch-enabled` is false is ignored.
- This replaces TortoiseGit's `CSelectRemoteRefDlg`, which asks the remote for its branches. It
  is a divergence (see `docs/divergences.md` below).

### Sync (`sync.slint`, `sync.rs`)

- Local Branch row: the drop-down list, then a `...` Button. Remote Branch: the combo, then a
  `...` Button. Both are disabled while a command runs (`running`), like the other controls that
  start work.
- New callbacks `pick-local()` and `pick-remote-branch()`.
- `pick-local()` runs `refbrowse` with `/rev:<selected local branch>` and `/pickkind:1`
  (`PICK_HEAD`). The pick goes through `combo_text`, then `select_or_add` on the local branch
  list. The list model and `local-index` are updated, and `refs-changed` is invoked.
- `pick-remote-branch()` runs `refbrowse` with
  `/rev:refs/remotes/<Remote URL text>/<Remote Branch text>` and `/pickkind:4`. With a pick,
  `split_remote_ref` gives the remote and the branch: Remote URL gets the remote, Remote Branch
  gets the branch, and `refs-changed` is invoked. That refresh runs on the worker, as every Sync
  refresh does since #44.
- A pick that arrives while a command runs is ignored. The buttons are disabled then, so this
  happens only when a command starts while a picker is open.

### Rebase (`rebase.slint`, `rebase.rs`)

- Upstream: the drop-down list, then a `...` Button, enabled exactly when the Upstream list is
  (`editable && !cherry-pick`). The row is hidden in cherry-pick mode, as today.
- New callback `pick-upstream()`. It runs `refbrowse` with `/rev:<selected upstream, or HEAD when
  none is selected>` and no `/pickkind`, so all kinds are listed.
- The pick goes through `combo_text`, then `select_or_add` on `State::upstreams`. The upstream
  list model and `upstream-index` are updated, and `refresh_list()` runs, the same path as
  choosing an Upstream entry.
- A pick that arrives after the dialog left the choose-commits stage (`editable` is false) is
  ignored.
- Branch gets no button, because TortoiseGit has none. The Onto check box and edit do not change.

### Request Pull (`subadd.slint`, `subadd.rs`)

- Start row: label, combo, then a `...` Button, disabled while `busy`.
- New callback `pick-start()`. It runs `log`; when Start is not empty, with `/range:<Start>` and
  `/rev:<Start>`. The picked SHA-1 goes into Start.
- A pick that arrives while `busy` is ignored.

### Commit Is On Refs (`extras.slint`, `extras.rs`)

- The commit row: the commit edit, then a `PickMenuButton`, then "Show log". The commit edit
  keeps the initial focus.
- New callback `pick-commit(int)`:
  - Entry 0 runs `refbrowse` with `/rev:HEAD` and no `/pickkind`. The full ref name goes into the
    commit edit unchanged (`refs/heads/main`), as TortoiseGit's `PickRef()` result does.
  - Entry 1 runs `log`; when the commit text is not empty, with `/range:<commit>` and
    `/rev:<commit>`. Entry 2 runs `reflog`. The SHA-1 goes into the commit edit.
- After a pick, the commit edit gets the focus and `commit-entered` is invoked, which loads the
  refs again.

### `docs/divergences.md`

- Line 193 (commitisonrefs): remove "commit picker button (Browse refs / Log / RefLog)" from the
  TortoiseGit column and "Commit is typed." from the KoopaGit column. The row keeps the
  multi-selection difference.
- "Remote operations" section, a new entry: "**Ref and branch browse buttons** in Push,
  Pull/Fetch, Sync, Rebase, Request Pull and Commit Is On Refs open their pickers as separate
  processes (see "Ref and commit pickers"). The dialog stays usable while a picker is open."
- "Remote operations" section, a new entry: "**Pull/Fetch Remote Branch `...`** opens Browse
  References with the remote-tracking branches, not TortoiseGit's `CSelectRemoteRefDlg`, which
  asks the remote for its branches. A branch that was never fetched is not listed, and with an
  Arbitrary URL the list shows the local remote-tracking branches. Reason: the issue asks for
  the existing picker processes, and KoopaGit has no remote-ref picker."
- Line 114 ("Ref and commit pickers") and line 163 (File Diff revision buttons) stay as they are.

### Tests

Keyboard tests, in the existing files and their style (`init`, `press`, `alt`, `counter`,
`recorder`, `enable_access_keys!`). Each test shows the dialog, moves the focus to the new
button by keyboard, and checks the callback:

- `keyboard_remote.rs`:
  - Push: Alt+L focuses Local, Tab reaches the menu button, and Space opens the drop-down; Down,
    Enter calls `pick-local(0)`. Pressing it again with Enter, then Down, Down, Down, Enter calls
    `pick-local(2)`. F4 opens it too, and Escape then closes it with no call and leaves the
    dialog open. From the Remote Branch combo (Alt+R), Tab and Space call `pick-remote-branch()`.
    With "Push all branches" checked, neither button calls back.
  - Pull/Fetch: Alt+B, Tab, Space calls `pick-remote-branch()`. With `remote-branch-enabled`
    false, the button is skipped by Tab and does not call back.
  - Sync: Tab from Local Branch reaches its `...`, and Space calls `pick-local()`. The same from
    Remote Branch calls `pick-remote-branch()`. With `running` true, neither calls back.
  - Rebase: Alt+U, Tab, Space calls `pick-upstream()`. With `editable` false, it does not.
- `keyboard_misc.rs` (where the Request Pull and Commit Is On Refs keyboard tests are):
  - Request Pull: Tab from Start reaches its `...`, and Space calls `pick-start()`. With `busy`
    it does not.
  - Commit Is On Refs: from the commit edit, Tab reaches the menu button. Space, Down, Enter calls
    `pick-commit(0)`. F4, Down, Down, Down, Enter calls `pick-commit(2)`.

When a Tab step lands somewhere else because of the layout, the test reaches the button by the
shortest keyboard path that does, and says so in a comment.

Unit tests in `pick.rs`:

- `combo_text`: `refs/heads/a/b` gives `a/b`, `refs/remotes/o/m` gives `remotes/o/m`,
  `refs/tags/v1` gives `tags/v1`, and a SHA-1 stays as it is.
- `split_remote_ref`: `refs/remotes/origin/feature/x` gives `("origin", "feature/x")`.
  `refs/heads/x` and `refs/remotes/origin` give `None`.
- `select_or_add`: a found entry keeps the list, and a missing one is appended.

`launcher_picker` does not change, and no test launches a second process.

## Out of scope

- A handler for Push's `local-changed` (TortoiseGit's `GetRemoteBranch`, which re-derives the
  push remote and remote branch from Local). Choosing a Local entry from the combo lacks it
  today too.
- A remote-ref picker that asks the remote for its branches (`CSelectRemoteRefDlg`).
- The Onto picker in Rebase (TortoiseGit's `&Onto` toggle button).
- Submodule Add's `...` next to Repository (a folder browser, not a ref picker).
- File Diff's revision buttons.

## To-dos

None.

## Decisions

### Decision 1: What shape does the Push and Commit Is On Refs menu button have?

- **A small arrow button that always opens the drop-down.** This is TortoiseGit's
  `CMenuButton` with `m_bDefaultClick = FALSE` and `m_bShowCurrentItem = FALSE`.
- **File Diff's shape:** a button that shows and runs the current entry, plus an arrow.

**Recommended:** a small arrow button that always opens the drop-down.
**Chosen:** a small arrow button that always opens the drop-down.
**Why:** that is how both TortoiseGit dialogs set the button up. It is one new component built
on the shared `KeyMenu`, and File Diff, whose upstream button has the other shape, stays as it
is.

### Decision 2: How does a picked ref become the field's text?

- **TortoiseGit's rule per dialog.** `PickRefForCombo`'s short name for a local branch and
  `refs/` removed otherwise in Push, Sync and Rebase. The branch part after the remote for the
  remote-branch buttons. The full ref name in Commit Is On Refs.
- **The shortest unambiguous name everywhere** (`v1`, `origin/main`).

**Recommended:** TortoiseGit's rule per dialog.
**Chosen:** TortoiseGit's rule per dialog.
**Why:** TortoiseGit is the spec. The `remotes/<remote>/<branch>` form also matches the entries
Rebase already lists, and `strip_ref_name` already implements the rule.

### Decision 3: What happens to a drop-down list that does not hold the picked ref?

- **Add it and select it**, as `PickRefForCombo` does.
- **Ignore the pick.**

**Recommended:** add it and select it.
**Chosen:** add it and select it.
**Why:** TortoiseGit adds it. Without that, a ref that only the picker shows (a tag in Rebase,
a branch created in Browse References) could not be chosen.

### Decision 4: What does Pull/Fetch's `...` open?

- **Browse References with remote-tracking branches only**, which fills Remote Branch and, with
  the Remote radio, selects the picked remote.
- **A new picker that asks the remote for its branches**, like TortoiseGit's
  `CSelectRemoteRefDlg`.

**Recommended:** Browse References with remote-tracking branches only.
**Chosen:** Browse References with remote-tracking branches only.
**Why:** the issue asks for the existing picker processes. Selecting the picked remote keeps the
remote and the branch from different remotes apart, which upstream's dialog prevents by showing
one remote only. The difference is recorded in `docs/divergences.md`.

### Decision 5: What happens when a pick arrives after the dialog moved on?

- **Apply it only while the button's own enable condition still holds** (Rebase still choosing
  commits, Request Pull not busy, Sync not running, Push not pushing all branches).
- **Always apply it.**

**Recommended:** apply it only while the enable condition holds.
**Chosen:** apply it only while the enable condition holds.
**Why:** the picker is a separate process, so the dialog can change state while it is open. A
late pick must not change the upstream of a running rebase or the Start of a running
`git request-pull`.

### Decision 6: Does Rebase's Branch get a browse button?

- **No**, because TortoiseGit has none.
- **Yes**, for symmetry with Upstream.

**Recommended:** no.
**Chosen:** no.
**Why:** TortoiseGit is the spec, and its Rebase dialog has a browse button for Upstream only.
