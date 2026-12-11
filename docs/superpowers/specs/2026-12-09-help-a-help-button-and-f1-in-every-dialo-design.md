# Help: a Help button and F1 in every dialog

Issue: #77

Superseded by #147: KoopaGit has no Help button, F1 does nothing and nothing opens the TortoiseGit manual (`2026-12-11-remove-the-help-button-that-opens-the-to-design.md`).

## Goal

Every KoopaGit dialog answers F1 the way TortoiseGit does: it opens the TortoiseGit manual at
the page for that dialog. Every dialog that has a `Help` button in TortoiseGit gets one in
KoopaGit, as the last button of the same button row. The button does the same as F1.

Today no dialog has a Help button and F1 does nothing. Only `/command:help` (and `rtfm`) opens
the manual, always at its front page (`crates/koopagit-dialogs/src/misc.rs:150`).

## What TortoiseGit does

Read in upstream at commit `6f26b379dd9423c4f12e9eb1cb1c76dfd7144218` (2026-12-02).

- **F1 and the Help button.** Every standalone dialog maps F1 (`ID_HELP`) and the `IDHELP`
  button to `HtmlHelp(IDD + HID_BASE_RESOURCE)` (`StandAloneDlg.h:263-267`,
  `StandAloneDlg.cpp:67,210`). The Settings property sheet does the same for the page that is
  shown (`Settings.cpp:219-223`).
- **Help id to page.** The manual's DocBook source marks each section with
  `<?dbhh topicname="HIDD_…"?>`. The build turns these marks into a table of
  `HIDD_<name>=<page>` lines (`doc/xsl/htmlchunk.xsl:19-61`, `doc/doc.build:356`). A page is a
  chunk file (`tgit-dug-commit.html`), with `#<section id>` when the mark sits in a section below
  the chunk (`tgit-dug-settings.html#tgit-dug-settings-main`).
- **Opening the page.** `CCommonAppUtils::StartHtmlHelp` (`CommonAppUtils.cpp:404-464`) looks the
  id up in that table. An id that is not in the table gets `index.html`. It opens the local copy
  of the manual when one is installed next to the program, and otherwise
  `https://tortoisegit.org/docs/tortoisegit/<page>`.
- **Dialogs without a page.** Upstream's `doc/scripts/TortoiseProcENG.ignore` lists the dialogs
  that have no page on purpose. Of those, KoopaGit has `IDD_COMMITISONREFS` and `IDD_SVNIGNORE`.
  F1 in them opens `index.html`.
- **The button.** Its caption is `Help`, with no `&` access key, in all 39 dialogs that have one
  (`TortoiseProcENG.rc`). It is always the last button of its row: `OK | Cancel | Help`,
  `C&ommit | Cancel | Help`, `Close | Help`, `Continue | Abort | Help`, `&Add | &Prune | OK |
  Help`. In the Log it sits at the right end of the row above `OK | Cancel`.

## Behaviour after the change

- **F1** in a dialog opens the manual page of that dialog in the default browser. F1 works
  wherever the focus is in the dialog, including in a text box or a list. Shift+F1, Ctrl+F1 and
  Alt+F1 do nothing new.
- **The Help button** opens the same page. It is a plain button with the caption `Help`. It is
  never the default button. It has no access key, so Alt+H keeps the meaning it has today
  (Reset's `&Hard`, Sync's `Fetc&h` / `Pus&h`, and so on).
- The dialog stays open and usable. The browser starts detached, as `/command:help` does today.
- When no browser can be started, KoopaGit shows the page's address in a message box, as
  `/command:help` does today.
- `/command:help` and `/command:rtfm` open `index.html`, as today.
- The URL is always `https://tortoisegit.org/docs/tortoisegit/<page>`. KoopaGit ships no local
  copy of the manual.

### Dialogs with a Help button and F1

The button goes at the end of the row named in the last column.

| Window (`.slint` component) | Upstream dialog | Help topic | Page | Button row after the change |
|---|---|---|---|---|
| `CommitDialog` | `IDD_COMMITDLG` | `HIDD_COMMITDLG` | `tgit-dug-commit.html` | Commit, Cancel, Help |
| `LogDialog` | `IDD_LOGMESSAGE` | `HIDD_LOGMESSAGE` | `tgit-dug-showlog.html` | the bottom row, after OK (Decision 5) |
| `FileListDialog` as Add | `IDD_ADD` | `HIDD_ADD` | `tgit-dug-add.html` | OK, Cancel, Help |
| `FileListDialog` as Revert | `IDD_REVERT` | `HIDD_REVERT` | `tgit-dug-revert.html` | OK, Cancel, Help |
| `FileListDialog` as Resolve | `IDD_RESOLVE` | `HIDD_RESOLVE` | `tgit-dug-conflicts.html` | OK, Cancel, Help |
| `RepoBrowserDialog` | `IDD_REPOSITORY_BROWSER` | `HIDD_REPOSITORY_BROWSER` | `tgit-dug-repobrowser.html` | OK, Cancel, Help |
| `ExportDialog` | `IDD_EXPORT` | `HIDD_EXPORT` | `tgit-dug-export.html` | OK, Cancel, Help |
| `CloneDialog` | `IDD_CLONE` | `HIDD_CLONE` | `tgit-dug-clone.html` | OK, Cancel, Help |
| `PullFetchDialog` | `IDD_PULLFETCH` | `HIDD_PULLFETCH` | `tgit-dug-pull.html` | OK, Cancel, Help |
| `PushDialog` | `IDD_PUSH` | `HIDD_PUSH` | `tgit-dug-push.html` | OK, Cancel, Help |
| `SvnDcommitDialog` | `IDD_SVNDCOMMITTYPE` | `HIDD_SVNDCOMMITTYPE` | `tgit-dug-svn-dcommit.html` | OK, Cancel, Help |
| `RequestPullDialog` | `IDD_REQUESTPULL` | `HIDD_REQUESTPULL` | `tgit-dug-patch.html` | OK, Cancel, Help |
| `SwitchDialog` | `IDD_GITSWITCH` | `HIDD_GITSWITCH` | `tgit-dug-checkout.html` | OK, Cancel, Help |
| `BranchTagDialog` | `IDD_NEW_BRANCH_TAG` | `HIDD_NEW_BRANCH_TAG` | `tgit-dug-branchtag.html` | OK, Cancel, Help |
| `ApplyPatchDialog` | `IDD_APPLY_PATCH_LIST` | `HIDD_APPLY_PATCH_LIST` | `tgit-dug-patch.html` | Apply, Cancel, Help |
| `FormatPatchDialog` | `IDD_FORMAT_PATCH` | `HIDD_FORMAT_PATCH` | `tgit-dug-patch.html` | Save unified diff since HEAD, OK, Cancel, Help |
| `MergeDialog` | `IDD_MERGE` | `HIDD_MERGE` | `tgit-dug-merge.html` | OK, Cancel, Help |
| `AbortMergeDialog` | `IDD_MERGEABORT` | `HIDD_MERGEABORT` | `tgit-dug-reset.html` | OK, Cancel, Help |
| `ResetDialog` | `IDD_RESET` | `HIDD_RESET` | `tgit-dug-reset.html` | OK, Cancel, Help |
| `RebaseDialog` | `IDD_REBASE` | `HIDD_REBASE` | `tgit-dug-rebase.html` | Continue, Abort, Help |
| `RefLogDialog` | `IDD_REFLOG` | `HIDD_REFLOG` | `tgit-dug-reflog.html` | OK, Cancel, Help |
| `SubmoduleAddDialog` | `IDD_SUBMODULE_ADD` | `HIDD_SUBMODULE_ADD` | `tgit-dug-submodules.html` | OK, Cancel, Help |
| `SendMailDialog` | `IDD_SENDMAIL` | `HIDD_SENDMAIL` | `tgit-dug-patch.html` | Send, Cancel, Help |
| `SyncDialog` | `IDD_SYNC` | `HIDD_SYNC` | `tgit-dug-sync.html` | Close, Help |
| `CleanDialog` | `IDD_CLEAN` | `HIDD_CLEAN` | `tgit-dug-cleanup.html` | OK, Cancel, Help |
| `CreateRepoDialog` | `IDD_CREATEREPO` | `HIDD_CREATEREPO` | `tgit-dug-create.html` | OK, Cancel, Help |
| `StashDialog` | `IDD_STASH` | `HIDD_STASH` | `tgit-dug-stash.html` | OK, Cancel, Help |
| `IgnoreDialog` | `IDD_IGNORE` | `HIDD_IGNORE` | `tgit-dug-ignore.html` | OK, Cancel, Help |
| `BrowseRefsDialog` | `IDD_BROWSE_REFS` | `HIDD_BROWSE_REFS` | `tgit-dug-browse-ref.html` | OK, Cancel, Help |
| `NewWorktreeDialog` | `IDD_WORKTREE_CREATE` | `HIDD_WORKTREE_CREATE` | `tgit-dug-worktrees.html#tgit-dug-worktree-create` | OK, Cancel, Help |
| `WorktreeListDialog` | `IDD_WORKTREE_LIST` | `HIDD_WORKTREE_LIST` | `tgit-dug-worktrees.html` | Add, Prune, OK, Help |
| `SettingsDialog` | property sheet | the shown page's topic (below) | see below | OK, Cancel, Apply, Help |

"OK, Cancel, Help" names the row's last buttons as KoopaGit has them today. Buttons before them
(Browse References' "Show nested refs", RefLog's "Search...") stay where they are. Where a
KoopaGit row has other buttons than upstream's, Help still goes last.

### Dialogs with F1 only

Upstream gives these dialogs no Help button. F1 still opens their page.

| Window | Upstream dialog | Help topic | Page |
|---|---|---|---|
| `FileDiffDialog` | `IDD_DIFFFILES` | `HIDD_DIFFFILES` | `tgit-dug-diff.html#tgit-dug-compare-revs` |
| `SubmoduleDiffDialog` | `IDD_DIFFSUBMODULE` | `HIDD_DIFFSUBMODULE` | `tgit-dug-diff.html#tgit-dug-submodulediff` |
| `WorkingTreeDialog` | `IDD_CHANGEDFILES` | `HIDD_CHANGEDFILES` | `tgit-dug-wcstatus.html#tgit-dug-wcstatus-2` |
| `StatisticsDialog` | `IDD_STATGRAPH` | `HIDD_STATGRAPH` | `tgit-dug-showlog.html#tgit-dug-showlog-5` |
| `NotesDialog` | `IDD_INPUTDLG` | `HIDD_INPUTDLG` | `tgit-dug-ignore.html` |
| `InputDialog` | `IDD_INPUTDLG` | `HIDD_INPUTDLG` | `tgit-dug-ignore.html` |
| `InputDialog` as Rename (`fileops::rename`, `extras::dropmove`) | `IDD_RENAME` | `HIDD_RENAME` | `tgit-dug-delete-copy-move.html#tgit-dug-delete-copy-move-move` |
| `InputDialog` as Bisect start (`misc.rs`) | `IDD_BISECTSTART` | `HIDD_BISECTSTART` | `tgit-dug-bisect.html` |
| `ProgressDialog` | `IDD_GITPROGRESS` | `HIDD_GITPROGRESS` | `tgit-dug.html` |
| `RevisionGraphDialog` | `IDD_REVISIONGRAPH` | `HIDD_REVISIONGRAPH` | `tgit-dug-revgraph.html` |
| `DeleteRemoteTagDialog` | `IDD_DELETEREMOTETAG` | `HIDD_DELETEREMOTETAG` | `tgit-dug-browse-ref.html` |
| `CommitIsOnRefsDialog` | `IDD_COMMITISONREFS` | `HIDD_COMMITISONREFS` | `index.html` (no page upstream) |
| `SvnIgnoreDialog` | `IDD_SVNIGNORE` | `HIDD_SVNIGNORE` | `index.html` (no page upstream) |
| `FirstStartDialog` | wizard pages | per page (below) | see below |

`NotesDialog` and the plain `InputDialog` open the Ignore page. That is upstream's own mapping for
`HIDD_INPUTDLG`, and KoopaGit keeps it.

### Settings pages

F1 and the Help button in Settings open the page of the settings page that is shown. The topic
sits on each `Page` in `crates/koopagit-dialogs/src/settings/pages.rs`.

| Page id | Label | Help topic |
|---|---|---|
| `main` | General | `HIDD_SETTINGSMAIN` |
| `look` | Context Menu | `HIDD_SETTINGSLOOKANDFEEL` |
| `extmenu` | Context Menu 2 | `HIDD_SETTINGSEXTMENU` |
| `dialog` | Dialogs 1 | `HIDD_SETTINGSDIALOGS` |
| `dialog2` | Dialogs 2 | `HIDD_SETTINGSDIALOGS2` |
| `dialog3` | Dialogs 3 | `HIDD_SETTINGSDIALOGS3` |
| `color1` | Colors 1 | `HIDD_SETTINGSCOLORS_1` |
| `color2` | Colors 2 | `HIDD_SETTINGSCOLORS_2` |
| `color3` | Colors 3 | `HIDD_SETTINGSCOLORS_3` |
| `alternativeeditor` | Alternative editor | `HIDD_SETTINGSPROGSALTERNATIVEEDITOR` |
| `gitconfig` | Git | `HIDD_SETTINGIT_CONFIG` |
| `gitremote` | Remote | `HIDD_SETTINREMOTE` |
| `gitcredential` | Credential | `HIDD_SETTINGSCREDENTIAL` |
| `hooks` | Hook Scripts | `HIDD_SETTINGSHOOKS` |
| `bugtraq` | Issue Tracker Integration | `HIDD_SETTINGSBUGTRAQ` |
| `bugtraqconfig` | Issue Tracker Config | `HIDD_SETTINGSBUGTRAQ_CONFIG` |
| `overlay` | Icon Overlays | `HIDD_SETTINGSOVERLAY` |
| `overlays` | Icon Set | `HIDD_SETOVERLAYICONS` |
| `proxy` | Network | `HIDD_SETTINGSPROXY` |
| `smtp` | Email | `HIDD_SETTINGSMTP` |
| `diff` | Diff Viewer | `HIDD_SETTINGSPROGSDIFF` |
| `merge` | Merge Tool | `HIDD_SETTINGSPROGSMERGE` |
| `save` | Saved Data | `HIDD_SETTINGSSAVEDDATA` |
| `blame` | KoopaGitBlame | `HIDD_SETTINGSTBLAME` |
| `udiff` | KoopaGitUDiff | `HIDD_SETTINGSUDIFF` |
| `advanced` | Advanced | `HIDD_SETTINGS_CONFIG` |

### First Start Wizard pages

| `page` | Page | Help topic |
|---|---|---|
| 0 | Start | `HIDD_FIRSTSTARTWIZARD_START` |
| 1 | Language | `HIDD_FIRSTSTARTWIZARD_LANGUAGE` |
| 2 | Git | `HIDD_FIRSTSTARTWIZARD_GIT` |
| 3 | User | `HIDD_FIRSTSTARTWIZARD_USER` |
| 4 | Authentication | `HIDD_FIRSTSTARTWIZARD_AUTHENTICATION` |

### Windows that get neither

- `MessageBox`: upstream's `CMessageBox` is not a standalone dialog and has no help topic.
- `AskPassDialog`: it clones `SshAskPass.exe`, a separate program with no help.
- `DiffViewer`, `ConflictViewer`, `UDiffViewer`, `BlameViewer`: they are KoopaGitMerge,
  KoopaGitUDiff and KoopaGitBlame. Upstream gives these programs a Help menu that opens the
  TortoiseGitMerge manual. That is a separate item (see "Out of scope").

## Design

### The topic table: `crates/koopagit-dialogs/src/help.rs` (new)

- `const PAGES: &[(&str, &str)]` holds upstream's table exactly as listed in "Upstream help table"
  below: 91 entries, sorted by topic. A comment names the upstream commit it was read from and how
  it was read (the `dbhh` marks in `doc/source/en/TortoiseGit`).
- `pub const MANUAL: &str = "https://tortoisegit.org/docs/tortoisegit/";`
- `pub fn page(topic: &str) -> &'static str` returns the topic's page, or `"index.html"` for an
  unknown or empty topic.
- `pub fn url(topic: &str) -> String` returns `MANUAL` followed by `page(topic)`.
- `pub fn open(topic: &str)` opens `url(topic)` in the default browser with
  `koopagit_core::process::spawn_detached`. When the spawn fails, it shows the URL with
  `msgbox::info("KoopaGit", &url)`, as `misc::help` does today.
- `fn browser_command(url: &str) -> std::process::Command` builds the command: `open <url>` on
  macOS, `xdg-open <url>` on Linux and the other Unix systems, and
  `rundll32 url.dll,FileProtocolHandler <url>` on Windows (Decision 6).
- `misc::help()` becomes `help::open(""); Ok(0)`, so `/command:help` keeps opening `index.html`.

### Slint: `crates/koopagit-ui/ui/keys.slint`

- A new global `HelpBridge { callback open(string); }`. Its argument is the help topic, such as
  `"HIDD_RESET"`. It is exported from `dialogs.slint`.
- `DialogKeys` gets `in property <string> help-topic;`. In `capture-key-pressed`, F1
  (`Key.F1`) with no Ctrl, Alt, Meta or Shift calls `HelpBridge.open(root.help-topic)` and is
  accepted, when `help-topic` is not empty. With an empty topic, F1 is rejected as today. The
  check comes before the access-key check, so it does not depend on `KeyboardPrefs.access-keys`.
- A new component `HelpButton`: a standard `Button` with the text `Help`, never `primary`, with
  `in property <string> topic;`. A click calls `HelpBridge.open(root.topic)`. It lays out like the
  other buttons of the row.

### Slint: `crates/koopagit-ui/ui/window.slint`

`KoopaWindow` gets `in-out property <string> help-topic;`. Each dialog component in the tables
above sets its own default (`help-topic: "HIDD_RESET";`). It binds
`keys := DialogKeys { help-topic: root.help-topic; … }` and, when it has a button,
`HelpButton { topic: root.help-topic; }` at the end of the row named in the table. The windows in
"Windows that get neither" set no topic.

Windows shared by several upstream dialogs:

- `FileListDialog` defaults to `"HIDD_ADD"`. `fileops.rs` gives `ListSpec` a
  `help_topic: &'static str` (`HIDD_ADD`, `HIDD_REVERT`, `HIDD_RESOLVE`), and `pick_files` calls
  `set_help_topic`.
- `InputDialog` defaults to `"HIDD_INPUTDLG"`, which `prompt::text` keeps. `fileops::input` gets
  a first argument `help_topic: &str` and calls `set_help_topic` with it. Its callers pass
  `"HIDD_RENAME"` (`fileops::rename` and both prompts in `extras::dropmove`) and
  `"HIDD_BISECTSTART"` (both prompts of bisect start in `misc.rs`). Upstream's Bisect Start dialog
  has a Help button. KoopaGit asks for the two revisions in two input boxes, which have none, so
  F1 is the way to its page there.
- `SettingsDialog` gets `in property <[string]> page-help-topics;` with one topic per page, in
  page order. Its topic is `root.page-help-topics[root.page]`. `settings/pages.rs` gives `Page` a
  `help: &'static str` field, filled from the Settings table above. `settings/mod.rs` fills
  `page-help-topics` from it, next to where it fills the page tree.
- `FirstStartDialog` chooses its topic from `root.page`, by the wizard table above.

### Rust: one handler for every window

`crates/koopagit-dialogs/src/window.rs` gets `pub fn install_help<C>(component: &C)`. It sets
`component.global::<HelpBridge>().on_open(|topic| crate::help::open(&topic))`. `prepare` calls
it, so every window shown through `prepare`, `run` or `show` gets it. The windows that call only
`apply_theme` (`prompt.rs` and any other the build finds) call `install_help` too. The build checks
every `<Component>::new()` in `koopagit-dialogs` for a window in the tables above.

### Tests

- **`help.rs` unit tests.** A known topic gives its page (`HIDD_RESET` gives
  `tgit-dug-reset.html`). An unknown or empty topic gives `index.html`. `url` joins `MANUAL` and
  the page, keeping a `#` anchor. `browser_command` gives the program and arguments for the
  platform the test runs on. `PAGES` is sorted and has no duplicate topic.
- **`settings/pages.rs` unit test.** For every `Env` the tests already build (in a repository or
  not, Windows or not), every page's `help` is a topic in `PAGES`.
- **`fileops.rs` unit test.** Add, Revert and Resolve give `HIDD_ADD`, `HIDD_REVERT` and
  `HIDD_RESOLVE`.
- **The table test: `crates/koopagit-dialogs/tests/help.rs` (new).** One table, built with a
  macro, has one row per window: the component, the topic F1 must send, the page it must resolve
  to, and whether it has a Help button. Shared windows have one row per use and set the inputs
  Rust sets (`set_help_topic`, `set_page_help_topics` with `set_page`, the wizard's `set_page`).
  For each row the test:
  1. creates the window, captures `HelpBridge.open` in a cell, shows it, and presses F1;
  2. checks the captured topic, and that `koopagit_dialogs::help::page` of it is the row's page;
  3. finds the element with the accessible label `Help`
     (`i_slint_backend_testing::ElementHandle::find_by_accessible_label`). A row with a button
     must find exactly one. A click on it (`invoke_accessible_default_action`) sends the same
     topic. A row without a button must find none.

  The same test then reads every `crates/koopagit-ui/ui/*.slint` file and collects each
  `export component <Name> inherits KoopaWindow`. Each name must have a row, or be in the
  exclusion list of "Windows that get neither". A new dialog without a help row fails the test.
- **F1 is not taken where there is no topic.** `MessageBox` with F1 pressed: no
  `HelpBridge.open` call.
- **Modifiers.** In `ResetDialog`, Shift+F1 and Ctrl+F1 send nothing.

### Documentation

- `docs/divergences.md`, first table: a row "Help pages". TortoiseGit opens the manual installed
  next to the program, else the online manual. KoopaGit always opens the online TortoiseGit
  manual at the same page, because it ships no manual of its own. This extends the "Product name"
  row's note that Help opens the TortoiseGit manual.
- `docs/divergences.md`, "Log, RefLog, Browse References, Reset": a row "Log Help button".
  TortoiseGit puts Help in its own row above Cancel. KoopaGit's Log has one button row and no
  Cancel, so Help is the last button of that row.

## Upstream help table

The content of `PAGES`, read from upstream at commit `6f26b379`:

```text
HIDD_ABOUT=tgit-introduction.html
HIDD_ADD=tgit-dug-add.html
HIDD_ADD_REMOTE=tgit-dug-settings.html#tgit-dug-settings-remote
HIDD_APPLY_PATCH_LIST=tgit-dug-patch.html
HIDD_AUTOTEXTTESTDLG=tgit-dug-commit.html#tgit-dug-commit-log
HIDD_BISECTSTART=tgit-dug-bisect.html
HIDD_BROWSE_REFS=tgit-dug-browse-ref.html
HIDD_BUGTRAQREGEXTESTER=tgit-dug-bugtracker.html#tgit-dug-bugtracker-link-regex
HIDD_CHANGEDFILES=tgit-dug-wcstatus.html#tgit-dug-wcstatus-2
HIDD_CHECKFORUPDATES=tgit-admins-upgradecheck.html
HIDD_CLEAN=tgit-dug-cleanup.html
HIDD_CLONE=tgit-dug-clone.html
HIDD_COMMITDLG=tgit-dug-commit.html
HIDD_CREATECHANGELIST=tgit-dug-changelists.html
HIDD_CREATEREPO=tgit-dug-create.html
HIDD_DELETEREMOTETAG=tgit-dug-browse-ref.html
HIDD_DIFFFILES=tgit-dug-diff.html#tgit-dug-compare-revs
HIDD_DIFFSUBMODULE=tgit-dug-diff.html#tgit-dug-submodulediff
HIDD_EXPORT=tgit-dug-export.html
HIDD_FIRSTSTARTWIZARD_AUTHENTICATION=tgit-dug-general.html#tgit-dug-general-auth
HIDD_FIRSTSTARTWIZARD_GIT=tgit-dug-settings.html#tgit-dug-settings-main
HIDD_FIRSTSTARTWIZARD_LANGUAGE=tgit-intro-install.html#tgit-intro-install-lang
HIDD_FIRSTSTARTWIZARD_START=index.html
HIDD_FIRSTSTARTWIZARD_USER=tgit-dug-settings.html#tgit-dug-settings-config
HIDD_FORMAT_PATCH=tgit-dug-patch.html
HIDD_GITPROGRESS=tgit-dug.html
HIDD_GITSWITCH=tgit-dug-checkout.html
HIDD_HISTORYDLG=tgit-dug-commit.html#tgit-dug-commit-log
HIDD_IGNORE=tgit-dug-ignore.html
HIDD_INPUTDLG=tgit-dug-ignore.html
HIDD_LFS_LOCKS=tgit-dug-lfslocking.html#tgit-dug-lfslocking-locks
HIDD_LOGMESSAGE=tgit-dug-showlog.html
HIDD_LOGORDERING=tgit-dug-showlog.html
HIDD_MERGE=tgit-dug-merge.html
HIDD_MERGEABORT=tgit-dug-reset.html
HIDD_NEW_BRANCH_TAG=tgit-dug-branchtag.html
HIDD_PULLFETCH=tgit-dug-pull.html
HIDD_PUSH=tgit-dug-push.html
HIDD_REBASE=tgit-dug-rebase.html
HIDD_REFLOG=tgit-dug-reflog.html
HIDD_RENAME=tgit-dug-delete-copy-move.html#tgit-dug-delete-copy-move-move
HIDD_REPOSITORY_BROWSER=tgit-dug-repobrowser.html
HIDD_REQUESTPULL=tgit-dug-patch.html
HIDD_RESET=tgit-dug-reset.html
HIDD_RESOLVE=tgit-dug-conflicts.html
HIDD_RESOLVESUBMODULECONFLICT=tgit-dug-conflicts.html#tgit-dug-conflicts-special-submodule
HIDD_RESOLVE_CONFLICT=tgit-dug-conflicts.html#tgit-dug-conflicts-special-delete-modify
HIDD_REVERT=tgit-dug-revert.html
HIDD_REVISIONGRAPH=tgit-dug-revgraph.html
HIDD_SENDMAIL=tgit-dug-patch.html
HIDD_SETOVERLAYICONS=tgit-dug-settings.html#tgit-dug-settings-icon-set
HIDD_SETTINGIT_CONFIG=tgit-dug-settings.html#tgit-dug-settings-config
HIDD_SETTINGSBUGTRAQ=tgit-dug-settings.html#tgit-dug-settings-hooks-issuetracker
HIDD_SETTINGSBUGTRAQADV=tgit-dug-settings.html#tgit-dug-settings-hooks-issuetracker
HIDD_SETTINGSBUGTRAQ_CONFIG=tgit-dug-bugtracker.html
HIDD_SETTINGSCOLORS_1=tgit-dug-settings.html#tgit-dug-settings-colours
HIDD_SETTINGSCOLORS_2=tgit-dug-settings.html#tgit-dug-settings-colours2
HIDD_SETTINGSCOLORS_3=tgit-dug-settings.html#tgit-dug-settings-colours3
HIDD_SETTINGSCREDENTIAL=tgit-dug-settings.html#tgit-dug-settings-credential
HIDD_SETTINGSDIALOGS=tgit-dug-settings.html#tgit-dug-settings-dialogs
HIDD_SETTINGSDIALOGS2=tgit-dug-settings.html#tgit-dug-settings-dialogs2
HIDD_SETTINGSDIALOGS3=tgit-dug-settings.html#tgit-dug-settings-dialogs3
HIDD_SETTINGSEXTMENU=tgit-dug-settings.html#tgit-dug-settings-look-feel-extended
HIDD_SETTINGSHOOKCONFIG=tgit-dug-settings.html#tgit-dug-settings-hooks
HIDD_SETTINGSHOOKS=tgit-dug-settings.html#tgit-dug-settings-hooks
HIDD_SETTINGSLOOKANDFEEL=tgit-dug-settings.html#tgit-dug-settings-look-feel
HIDD_SETTINGSMAIN=tgit-dug-settings.html#tgit-dug-settings-main
HIDD_SETTINGSMTP=tgit-dug-settings.html#tgit-dug-settings-network-email
HIDD_SETTINGSOVERLAY=tgit-dug-settings.html#tgit-dug-settings-overlay
HIDD_SETTINGSOVERLAYHANDLERS=tgit-dug-settings.html#tgit-dug-settings-overlay-handlers
HIDD_SETTINGSPROGSADV=tgit-dug-settings.html#tgit-dug-settings-Progs-Adv
HIDD_SETTINGSPROGSALTERNATIVEEDITOR=tgit-dug-settings.html#tgit-dug-settings-alternativeeditor
HIDD_SETTINGSPROGSDIFF=tgit-dug-settings.html#tgit-dug-settings-Diff
HIDD_SETTINGSPROGSMERGE=tgit-dug-settings.html#tgit-dug-settings-Merge
HIDD_SETTINGSPROXY=tgit-dug-settings.html#tgit-dug-settings-network
HIDD_SETTINGSSAVEDDATA=tgit-dug-settings.html#tgit-dug-settings-saved-data
HIDD_SETTINGSTBLAME=tgit-dug-settings.html#tgit-dug-settings-tortoiseblame
HIDD_SETTINGSUDIFF=tgit-dug-settings.html#tgit-dug-settings-tortoiseudiff
HIDD_SETTINGS_CONFIG=tgit-dug-settings.html#tgit-dug-settings-registry
HIDD_SETTINREMOTE=tgit-dug-settings.html#tgit-dug-settings-remote
HIDD_STASH=tgit-dug-stash.html
HIDD_STATGRAPH=tgit-dug-showlog.html#tgit-dug-showlog-5
HIDD_SUBMODULE_ADD=tgit-dug-submodules.html
HIDD_SUBMODULE_UPDATE=tgit-dug-submodules.html
HIDD_SVNDCOMMITTYPE=tgit-dug-svn-dcommit.html
HIDD_SVNPROGRESS=tgit-dug.html
HIDD_SYNC=tgit-dug-sync.html
HIDD_TOOLASSOC=tgit-dug-settings.html#tgit-dug-settings-Progs-Adv
HIDD_URL=tgit-dug.html
HIDD_WORKTREE_CREATE=tgit-dug-worktrees.html#tgit-dug-worktree-create
HIDD_WORKTREE_LIST=tgit-dug-worktrees.html
```

Some topics belong to dialogs KoopaGit does not have as windows yet (LFS Locks, Submodule Update,
Add Remote, Resolve Conflict). They stay in the table, so a dialog built later only sets its
topic and adds its row to the table test.

## Out of scope

- F1 and the Help menu in KoopaGitMerge, KoopaGitBlame and KoopaGitUDiff. Upstream opens the
  TortoiseGitMerge manual from these programs, which is a separate table and a separate item.
- Shift+F1 ("What's This?" context help).
- An `&Help` access key (Decision 1).
- A local copy of the manual.

## To-dos

None.

## Decisions

### Decision 1: Does the Help button get an `&Help` access key, as the issue asks?

- **No access key, as upstream.** The caption is `Help` in every upstream dialog. F1 is the
  keyboard way to Help.
- **`&Help` (Alt+H).** As the issue's point 3 asks.

**Recommended:** no access key, as upstream.
**Chosen:** no access key, as upstream.
**Why:** TortoiseGit is the spec. All 39 upstream Help buttons are captioned `Help` without `&`,
and `docs/spec/spec-keyboard.md` already notes "No mnemonic on: … Help" for Sync. Alt+H is taken
in many dialogs (Reset's `&Hard`, Sync's `Fetc&h` / `Pus&h`, Settings' `C&heck now`), so `&Help`
would steal or clash with existing keys. F1 gives keyboard users the same action.

### Decision 2: Where does the table from help topic to page live?

- **In Rust, in `koopagit-dialogs/src/help.rs`, keyed by upstream topic names.** Slint sends a
  topic such as `HIDD_RESET`. Rust resolves it.
- **In each `.slint` file, as a page name.** Each dialog carries its page directly.

**Recommended:** in Rust, keyed by upstream topic names.
**Chosen:** in Rust, keyed by upstream topic names.
**Why:** the table is upstream's own, copied once and checked whole by tests. Keeping the upstream
topic names in the dialogs makes each dialog's link easy to check against upstream's resource ids.
The `.slint` files stay free of URLs.

### Decision 3: How does a click or F1 reach Rust?

- **One Slint global `HelpBridge`, installed once per window in `window::prepare`.** No dialog's
  Rust code changes, except the few that share a window between upstream dialogs.
- **A `help()` callback on each dialog, wired in each dialog's Rust file.** Some 40 more call
  sites.

**Recommended:** one global, installed in `window::prepare`.
**Chosen:** one global, installed in `window::prepare`.
**Why:** `FileListBridge` already uses this pattern. Every window passes through `prepare` (or
`apply_theme`), so one call covers all of them, and the table test checks the Slint side.

### Decision 4: Which windows answer F1?

- **Every TortoiseProc dialog KoopaGit has, with the Help button only where upstream has one.**
- **Only the dialogs with a Help button.**

**Recommended:** every TortoiseProc dialog, with the button only where upstream has one.
**Chosen:** every TortoiseProc dialog, with the button only where upstream has one.
**Why:** upstream's F1 works in every standalone dialog (`spec-keyboard.md` §0), and its help
table has topics for dialogs without a button (Compare Revisions, Working Tree, Progress).
Message boxes, the askpass prompt and the viewer programs are left out, as upstream has no topic
for them in this table.

### Decision 5: Where does the Log's Help button go?

- **The last button of the Log's single bottom row, after OK.**
- **A row of its own above OK, as upstream.**

**Recommended:** the last button of the bottom row, after OK.
**Chosen:** the last button of the bottom row, after OK.
**Why:** KoopaGit's Log already has one bottom row and no Cancel. A row of its own for one button
would take height from the list. Help stays at the right end, as upstream. The difference is
recorded in `docs/divergences.md`.

### Decision 6: How is the browser started on Windows?

- **`rundll32 url.dll,FileProtocolHandler <url>`.** Hands the URL to the default browser as
  `ShellExecute` does, with the `#` anchor.
- **`explorer <url>`, as `misc::help` does today.**
- **`cmd /C start "" <url>`.**

**Recommended:** `rundll32 url.dll,FileProtocolHandler <url>`.
**Chosen:** `rundll32 url.dll,FileProtocolHandler <url>`.
**Why:** many pages carry an anchor (`#tgit-dug-settings-main`), and every Settings page needs
one. `explorer` is not reliable with a fragment, and `cmd` parses the URL as a shell line.
`FileProtocolHandler` is the documented way to open a URL like `ShellExecute` does, which is what
upstream calls.

### Decision 7: How does the table test find every dialog?

- **A table of rows plus a scan of `ui/*.slint` for `inherits KoopaWindow`.** A new window with no
  row, and not in the exclusion list, fails the test.
- **A table of rows only.**

**Recommended:** the table plus the scan.
**Chosen:** the table plus the scan.
**Why:** the issue asks for a test that every dialog maps to a page. Without the scan, a dialog
added later could miss its row and the test would still pass.
