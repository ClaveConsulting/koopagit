# RefLog / Browse References: a confirmed action acts only on the entries it asked about

Issue: #24

## Goal

When the user confirms Delete, Revert or Clear stash in the RefLog, or Delete in Browse
References, KoopaGit acts on exactly the entries named in the question, or on nothing.

TortoiseGit asks these questions in modal message boxes, so the list cannot change while the
question is open. KoopaGit asks them in the dialog's notice bar (see "Questions inside dialogs" in
`docs/divergences.md`). The dialog stays live, so three things can happen between the question and
the answer:

1. The list reloads: F5, a change in the RefLog's "Ref:" box, a finished progress job, Reset, Edit
   Notes, or an applied rename / description / upstream in Browse References.
2. Another window changes the repository (for example, it creates a stash) without a reload here.
3. Another notice replaces the question, for example the clipboard-failure notice with an "OK"
   button.

Today the RefLog stores row numbers in its pending action and resolves them against the current
list when the user clicks. So "Delete" on `stash@{2}`, then F5 after a new stash, drops the wrong
stash. In both dialogs the pending action survives another notice, so "OK" on the clipboard notice
(button 0) runs the pending delete.

## Behaviour after the change

### Both dialogs

- **A question remembers what it is about, not where it was.** The pending action stores the
  entries' identity, listed per action below.
- **A reload withdraws the question.** When the list reloads while a question is pending, the
  pending action is dropped and the notice bar is cleared. When no question is pending, a reload
  leaves the notice bar as it is, so an error notice is not wiped by an unrelated reload.
- **Any other notice withdraws the question.** Every notice the dialog shows (errors, the
  clipboard-failure notice, the out-of-date notice) drops the pending action first. Only the
  question itself sets one. So a click on an unrelated notice's button never runs a pending
  action.
- **Delete checks the repository again when the user answers.** Before it builds any command, the
  dialog reads the current state from git and compares it with the stored identity. When any
  stored entry is missing or now points at another commit, nothing runs. The notice bar shows, as
  an error: "The current view seems to be out of date. Please refresh, e.g. by pressing F5 and
  recheck the selection." This is the text the RefLog already shows when the menu opens on a stale
  view. When KoopaGit cannot read the state at all (no repository, a git error), it refuses in the
  same way.
- The answer buttons, the question texts and the commands that run are unchanged.

### RefLog (`crates/koopagit-dialogs/src/reflog.rs`)

| Action | What the pending action stores | Check when the user answers |
| --- | --- | --- |
| Delete Ref... | The ref name (for example `refs/stash`) and, per entry, its full selector (`refs/stash@{2}`) and commit id. | Re-read that ref's reflog. Every stored selector must exist and have the same commit id. Then the commands run, last to first, as today. |
| Revert changes by this commit | The commit ids, in list order, and the chosen parent. | None. A revert acts on commit ids, which do not move. |
| Clear stash | Nothing beyond the action itself. | None. It clears every stash, and a reload withdraws it. |

The existing out-of-date check when "Delete Ref..." is chosen from the menu stays.

### Browse References (`crates/koopagit-dialogs/src/refbrowse.rs`)

| Action | What the pending action stores | Check when the user answers |
| --- | --- | --- |
| Delete (list menu, tree menu, "Delete all tags") | Per ref: its full name, the flags the delete commands need (today's `RefLeaf`), and its commit id (`RefInfo::id`). | Re-read the refs (`Repo::ref_infos`). Every stored full name must exist with the same id. Then `menu::delete_commands` runs as today. |

For a remote branch, the check compares the local remote-tracking ref. That is what the user saw in
the list.

## Design

- A new module `crates/koopagit-dialogs/src/confirm.rs` holds one generic type for a pending
  question, used by both dialogs. Its operations: ask (store a pending action), withdraw (drop it
  and say whether one was pending), and answer with a button index (take it, and hand it back
  only for button 0). It has no Slint or git code, so unit tests cover it directly.
- In each dialog, `State` holds this type in place of `pending: Pending`. The dialog's `Pending`
  enum keeps its variants, with the stored data from the tables above.
- `Actions::notice` withdraws first, then shows the notice. A new `Actions::confirm(text,
  buttons, pending)` shows the question and then asks. The RefLog's Revert, Delete Ref and Clear
  stash, and Browse References' `ask_delete`, use it. `ask_delete` takes the selected `RefInfo`
  values, so it has the ids.
- Each dialog's `reload` closure withdraws, and clears the notice bar when something was pending.
- The checks at answer time are pure functions, so they can be tested without a window:
  - `reflog::resolve_delete(pending, fresh: &[ReflogEntry]) -> Option<Vec<ReflogEntry>>`
  - `refbrowse::resolve_delete(pending, fresh: &[RefInfo]) -> Option<Vec<RefLeaf>>`

  Each returns `None` when any stored entry is missing or has another id. `notice_clicked` reads
  the fresh state, calls the function, and runs the commands or shows the out-of-date notice.

### Tests

The build adds unit tests. Driving a whole dialog would run a progress window and the event loop,
so the tests cover the parts that decide what runs:

- `confirm.rs`: an unrelated notice (a withdraw) after a question means that answering with button
  0 returns nothing. A reload (a withdraw) reports that a question was pending. Button 1 returns
  nothing and clears the pending action. Button 0 after a plain ask returns the action once.
- `reflog.rs`, against a temporary repository with three stashes: a pending delete of
  `refs/stash@{1}` resolves to that entry while nothing changed, and its command is
  `stash drop -- stash@{1}`. After one more `git stash push` shifts the rows, the same pending
  delete resolves to `None`, so no stash is dropped.
- `refbrowse.rs`, with `RefInfo` values: the same refs resolve to their leaves. A ref that now has
  another id, or that is gone, makes the result `None`.

### Documentation

`docs/divergences.md`, row "Questions inside dialogs": add one sentence after the KoopaGit
column's text: "Because the dialog stays usable, a question is withdrawn when the list reloads or
another notice replaces it, and a delete is checked against the repository again when confirmed."

## Out of scope

- Other dialogs that use a notice-bar question (Commit, Rebase, viewers). The issue names only
  these two dialogs.
- A change that lands after the check and before git runs. The window is milliseconds long, and
  TortoiseGit has the same window.

## To-dos

None.

## Decisions

### Decision 1: What happens to a pending question when the list reloads?

- **Withdraw it.** Drop the pending action and clear the notice bar. The user asks again on the
  new list.
- **Keep it and check it at the answer.** The question stays, and the answer re-validates.

**Recommended:** withdraw it.
**Chosen:** withdraw it.
**Why:** the question text may name a count or a selector that no longer matches the list on
screen. A modal box in TortoiseGit can never outlive a reload either, so withdrawing is closest to
it.

### Decision 2: Does Delete still check the repository at the answer, given a reload withdraws?

- **Yes, re-read and compare ids.** Covers another window changing the repository without a reload
  here.
- **No, rely on the withdraw.**

**Recommended:** yes.
**Chosen:** yes.
**Why:** the issue's own trigger is another window creating a stash. Without F5 nothing reloads, and
`stash@{2}` would name a different stash. Reading one reflog or the ref list is cheap.

### Decision 3: What identity does each pending action store?

- **Selector and id for RefLog deletes, ids for Revert, full name and id for ref deletes.**
- **Selector and id everywhere in the RefLog.**

**Recommended:** the first option.
**Chosen:** the first option.
**Why:** a delete acts by selector or ref name, so it needs the id to notice that the name moved. A
revert acts by commit id only, so the id alone is exact.

### Decision 4: Which notices withdraw a pending question?

- **Every notice except the question itself.**
- **Only notices with buttons.**

**Recommended:** every notice.
**Chosen:** every notice.
**Why:** any notice replaces the question's text and buttons, so the question is no longer on
screen. One rule in `Actions::notice` cannot be forgotten by a future notice.

### Decision 5: Where does the pending-question logic live?

- **One shared module, `confirm.rs`, used by both dialogs.**
- **The same few lines written into each dialog.**

**Recommended:** one shared module.
**Chosen:** one shared module.
**Why:** both dialogs need the same three rules, and a shared type is the piece the unit tests can
cover without a window.

### Decision 6: What does the user see when a confirmed delete is refused?

- **The existing out-of-date notice, as an error.**
- **A new text that names the entries that changed.**

**Recommended:** the existing notice.
**Chosen:** the existing notice.
**Why:** it is TortoiseGit's text for the same situation, and the RefLog already shows it. A new
text would be a KoopaGit addition.

### Decision 7: How are the regression tests written?

- **Unit tests of the shared type and the pure resolve functions, one with a real temporary
  repository.**
- **Tests that drive the whole dialog through its callbacks.**

**Recommended:** unit tests.
**Chosen:** unit tests.
**Why:** a confirmed delete starts a progress window and its own event loop, which the headless
test backend runs poorly. The unit tests cover every rule that decides what runs.
