# Settings: wire or hide the options nothing reads, project-level tgit.* keys, the action log, Advanced page and Saved Data buttons

Issue: #98

## Goal

No control on the Settings dialog does nothing when a person changes it. Each option the pages
in scope save is either read by the part of KoopaGit it controls, or it is shown disabled and
marked "not available", with a row in `docs/divergences.md` that says why. The project-level
`tgit.*` keys in `.tgitconfig` take effect. The Saved Data, Advanced, Remote, Colors, Git and
Issue Tracker Config pages do what TortoiseGit's do. A test keeps it that way: it fails when a
page saves a key that no code reads and that is not marked.

#44 (batched config reads, key escaping, Clear side effects) is merged. This spec builds on it.

## What is wrong today

Found at commit `34a54e6`.

- **Saved, never read.** `NoSounds`, `Autocompletion`, `AutocompleteParseTimeout`,
  `SyncDialogRandomPos`, `RefCompareHideUnchanged` (Dialogs 2), `MSysGitExtra`, `VersionCheck`
  (General), `tgit.icon`, `tgit.projectlanguage` (Dialogs 3), `TGitCacheRecurseSubmodules`,
  `ShowOverlaysOnlyNonElevated` (Icon Overlays) and `MaxLinesInLogfile` (Saved Data) have no
  reader. `TagOptNoTagsWarning` is cleared by "Stored decisions" but never written.
- **Project level.** The Commit dialog reads `tgit.logminsize` and `tgit.warnnosignedoffby` with
  a plain `git config --get` (`commit.rs:499-504`, `commit.rs:776-778`). A value saved at the
  Project level (`.tgitconfig`) is never seen. `bugtraq.*` does read `.tgitconfig`
  (`bugtraq.rs:76`), but below the global and system config, and not at all in a bare
  repository.
- **Saved Data.** Nothing writes the action log (`settings/mod.rs:1263`). "Show" opens a file
  that does not exist. "Log messages (Show log dialog)" and "Authentication data" have a Clear
  button that does nothing (`settings/mod.rs:394`, `:438`).
- **Advanced** lists only the keys that happen to be stored (`settings/mod.rs:904-920`). An
  option that was never stored, such as `NamedRemoteFetchAll` or `FetchVerbose`, cannot be set.
- **Remote.** No warning when the name collides with another remote's fetch refspec. No hint
  on an empty list. Save rewrites every field of the remote, not only the changed ones
  (`settings/mod.rs:1009-1052`).
- **Colors 1 / Colors 3 "Restore Default"** reset only the colour rows (`settings/mod.rs:1189`).
- **Git page** has "View systemwide gitconfig" but no "Edit systemwide gitconfig".
- **Issue Tracker Config.** `bugtraq.logregex` is one line, but upstream stores two. There is no
  "Test" button.

## How TortoiseGit does it

Read in upstream `master` (gitlab.com/tortoisegit/tortoisegit), December 2026.

- **Extra PATH.** `CGit::CheckMsysGitDir` adds the git folder and then `MSysGitExtra` to the
  `PATH` of the environment every git child gets (`m_Environment.AddToPath`). `AddToPath`
  appends to the end of `PATH` and skips a folder that is already in it.
- **Show Environment Variables** (`SetMainPage.cpp`, `OnBnClickedButtonShowEnv`) runs
  `cmd /c set` with git's environment into a temp file, makes the file read-only and opens it
  in the alternative editor. On failure: "Could not get environment variables:" and the error.
- **Sync position** (`SyncDlg.cpp`). When `/seq:<n>` is given with `n > 0` and
  `SyncDialogRandomPos` is on, `n` becomes `n % 5`, and the window moves up by `n * 30` px. When
  its top would leave the screen, 150 px are added back.
- **Stored tag question** (`SettingGitRemote.cpp`, `OnApply`).
  `CMessageBox::ShowCheck(..., IDS_PROC_GITCONFIG_ASKTAGOPT, ..., MB_YESNO,
  L"TagOptNoTagsWarning", IDS_MSGBOX_DONOTSHOWAGAIN)`. With the box ticked, the answer (`IDYES` 6
  or `IDNO` 7) is stored under that name. Later calls return it without asking.
- **Project properties** (`ProjectProperties.cpp`, `ReadProps`) read one config built from these
  levels, highest first: the repository's own config, `.tgitconfig` of the work tree (in a bare
  repository `HEAD:.tgitconfig`), global, XDG, system.
- **Action log** (`LogFile.cpp`). The progress dialog (`CProgressDlg::WriteLog`) and the
  progress list (`CGitProgressList`) write to `<LocalAppData>\TortoiseGit\logfile.txt` when they
  end. A block is an empty line, then `<short date> - <time> - <repository path>`, then every
  line of the output window, then the "user cancelled" text when the user aborted. Before
  writing, `Close()` trims the file so that the old lines plus the new block are at most
  `MaxLinesInLogfile` lines (default 4000). It keeps the newest lines. `MaxLinesInLogfile = 0`
  turns the log off. Saved Data's "Show" opens the file in the text viewer, and "Clear" deletes
  it. Both buttons are enabled only when the file exists.
- **Saved Data, other rows** (`SetSavedDataPage.cpp`). "Log messages (Show log dialog)" is always
  disabled: its count loop is commented out, and the count is -1. "Authentication data" counts
  and deletes the Windows credentials whose target matches `git:*`, plus `TortoiseGit\Auth` and
  the Subversion auth folder.
- **Advanced** (`SettingsAdvanced.cpp`, `SettingsAdvanced.h`) lists a fixed set of 52 values with
  their defaults. Columns: name, value. A bool shows `true` or `false` and accepts only `true`,
  `false` or an empty text. A DWORD accepts only decimal digits or an empty text. An empty text
  removes the value. Any other valid text is written only when it differs from the current
  value.
- **Remote page** (`SettingGitRemote.cpp`).
  - One second after the page opens, when the name is empty and the list has no remotes, a
    "Hint" balloon on the URL field says: "When you type the URL, the remote name will be
    automatically filled with "origin" if the remote name is empty, so you do not have to."
  - On every change of the name, a warning balloon "This remote name collides with fetch
    refspec of other remotes\nPlease use another name" shows when the name collides. The check
    reads the local config's `remote.*.fetch`, `svn-remote.*.fetch`, `svn-remote.*.branches` and
    `svn-remote.*.tags`. It skips `remote.<name>.fetch` itself. A value collides when it holds
    `:refs/remotes/<name>` followed by its end or by `/`.
  - A changed-field mask has a bit for name, URL, push URL, PuTTY key, tags, prune and push
    default. Selecting a remote clears it. "Add New/Save" sets every bit. Apply writes only the
    fields whose bit is set.
- **Colors** "Restore Default". Colors 1 resets its eight colours and unchecks "Use local branch
  color for current branch". Colors 3 resets its eight line colours, "Line width" to 2 and "Node
  size" to 10. Neither touches "Dark theme". Nothing is written until Apply.
- **Git page** has "Edit systemwide gitconfig" (elevated when the user is not an administrator)
  and "View systemwide gitconfig" (shown when the user is not an administrator).
- **Issue Tracker Config** (`SettingsBugtraqConfig.cpp`). `bugtraq.logregex` is two lines: the
  message part expression, then the Bug-ID expression. It has an inherit check box. "Test" is
  enabled when the level is not Effective and logregex does not inherit. It opens "Bugtraq Regex
  Tester" (`IDD_BUGTRAQREGEXTESTER`): "Sample text:" (an editable sample message), "Message part
  expression:", "Bug-ID expression:", OK and Cancel. While both expressions are valid, the
  matching Bug-IDs are highlighted in the sample. OK writes the two expressions back into the
  page field.

## Design

The work comes in four parts. Each part builds and passes the checks on its own. The task plan
follows this order.

### Part 1: core (`koopagit-core`)

#### 1.1 One lookup for project properties (`gitconfig.rs`, `bugtraq.rs`)

A new type `ProjectConfig` holds three `ConfigMap`s of one repository: Local, Project and
Effective. `Repo::project_config()` reads them, and `ProjectConfig::get(key)` returns the first
value found in this order:

1. Local (`git config --local --list -z`).
2. Project: `.tgitconfig` in the work tree (`git config --file <path> --list -z`), when the file
   exists. In a bare repository, the Project map comes from
   `git config --blob HEAD:.tgitconfig --list -z`. A repository without that blob has an empty
   Project map.
3. Effective (`git config --list -z`, which also holds global, XDG and system).

This is upstream's order (Decision 2). The Project map is read only when a key is missing from
Local, as `bugtraq()` does today. `ProjectConfig::non_empty(key)` trims and drops empty values.

Readers that use it:

- `Repo::bugtraq()` replaces its own Effective-then-Project lookup with `project_config()`.
- The Commit dialog reads `tgit.logminsize` (a number, 0 when unset or not a number) and
  `tgit.warnnosignedoffby` (true only for a git true value) through `project_config()`. The two
  plain `git config --get` calls go.
- `GitConfig::get(Effective, key, honor_project = true)` and the Settings dialog's
  `config_value` follow the same order: Local, then Project, then Effective. Pages that do not
  honor the project file keep reading Effective alone.

#### 1.2 The action log (`actionlog.rs`, new)

- `actionlog::path()` is `logfile.txt` beside the settings file, where `action_log()` in
  `settings/mod.rs` points today. That function moves here, and the dialog calls this one.
- `actionlog::append(repo: &Path, lines: &[String], max_lines: u32) -> io::Result<()>`:
  - Does nothing when `max_lines` is 0.
  - Builds the block: an empty line, then `YYYY-MM-DD - HH:MM:SS - <repo path>` in local time,
    then `lines`.
  - Takes an exclusive lock on `logfile.txt.lock`, as `settings.ini.lock` does for the settings
    file. It waits up to 2 seconds, then gives up and writes nothing, as upstream gives up after
    10 tries of 200 ms.
  - Reads the old file, if any. It keeps the newest `max(max_lines, new) - new` old lines, where
    `new` is the number of lines in the block. It writes the kept lines and the block to a temp
    file beside it and renames that over `logfile.txt`. Each line ends with `\n`.
- `MaxLinesInLogfile` is read with `Settings::dword(.., 4000)`.

#### 1.3 Extra PATH and the environment of git children (`git_cli.rs`, `koopagit-proc/src/main.rs`)

- At start, after it sets the git path (`main.rs:157-164`), the launcher reads `MSysGitExtra`.
  It splits the value with `std::env::split_paths`. It appends each folder that is not already
  in `PATH` to the end of `PATH`, and sets `PATH` for its own process. Every git child and every
  launcher it starts inherits it.
- `Git::environment() -> Vec<(OsString, OsString)>`: the variables a git child of this `Git`
  gets. This is the process environment with the variables `Git::command` sets laid over it
  (`GIT_TERMINAL_PROMPT`, `GIT_EDITOR`, `GIT_PAGER`, `LC_ALL`, `GIT_OPTIONAL_LOCKS` and the askpass
  ones). `Git::command` and `Git::environment` use one list of these variables, so they cannot
  drift apart.

#### 1.4 Bug-ID matching (`bugtraq.rs`)

`BugTraq::find_ids(logregex: &str, text: &str) -> Result<Vec<String>, String>`, the matching
upstream's `ProjectProperties::FindBugID` does:

- Two lines: line 1 (message part) finds the parts of the text. Line 2 (Bug-ID) finds the IDs
  inside each part. The IDs are the Bug-ID matches, using group 1 when the expression has groups.
- One line: that expression finds the IDs directly, from its groups (every group of every match),
  or from the whole match when it has no groups.
- An expression that does not compile is an `Err` with the regex error text.

Only the Settings test window uses it in this item.

#### 1.5 Submodule status for overlays (`status.rs`, `koopagit-shell/src/overlay.rs`)

- `OverlaySettings` gains `recurse_submodules`: `TGitCacheRecurseSubmodules` is on and
  `CacheType` is 1 (Default). Upstream honours it only in its default cache, and the row is only
  enabled there.
- The status run behind overlays and the context menu (`path_states`, `folder_status`) takes the
  flag. When it is on, the run checks submodules for uncommitted changes
  (`gix::status::Submodule::AsConfigured { check_dirty: true }`). A submodule with changes then
  counts as modified, and so do the folders above it. When it is off, the run stays as today:
  only a submodule whose checked-out commit differs from the index counts as modified.

### Part 2: the progress dialog, Sync and the Windows shell extension

#### 2.1 Writing the action log (`progress.rs`)

When the job's thread ends (`start_inner`, after `run_commands`), it calls `actionlog::append`
with the job's work tree (`job.git.workdir()`). The lines are the output window's text, split
into lines. That text already holds every command line, because `run_commands` echoes each one.
When the user aborted, a last line `User canceled` is added. A failed write is ignored, as
upstream ignores it. Every progress-dialog job is logged, including follow-up jobs started from
its buttons. Other ways KoopaGit runs git are not logged (Decision 3).

#### 2.2 `/seq` and `SyncDialogRandomPos` (`sync.rs`, `koopagit-proc/src/cli.rs`)

- The launcher accepts `/seq:<n>` for `sync`, and the CLI spec gets the `--seq` option.
- After the Sync window's stored position is applied, and when `n > 0` and
  `SyncDialogRandomPos` is on, the window moves up by `(n % 5) * 30` logical px. When its top
  would then be above the screen's top, 150 logical px are added back.
- KoopaGit's own menus do not pass `/seq`. A script or a command line can.

#### 2.3 `ShowOverlaysOnlyNonElevated` (`koopagit-explorer`)

- On Windows, when the setting is on and the process that loaded the extension runs elevated
  (`GetTokenInformation(TokenElevation)`), `IsMemberOf` returns `S_FALSE` for every path. Such a
  process then shows no overlays. The setting is read with the other overlay settings
  (`com.rs:136-144`, refreshed at most every two seconds). The answer to "is this process
  elevated" is read once per process.
- Add any `windows` crate feature the call needs to `koopagit-explorer/Cargo.toml`.

### Part 3: the Settings dialog (`koopagit-dialogs/src/settings`, `koopagit-ui/ui/settings.slint`)

#### 3.1 Marking an option "not available"

- `Opt` gains `unavailable: bool`, set with `.unavailable()`. Such a row is disabled, and its
  label ends with ` (not available in KoopaGit)`. Its value is shown, but it cannot be changed.
- Options that only exist on one platform are left out of the page on the others. That is how
  the Putty Key field works today.

Options marked unavailable on every platform (Decision 1):

| Page | Option | Key | Why |
|---|---|---|---|
| Dialogs 2 | Disable sounds | `NoSounds` | KoopaGit plays no sounds. |
| Dialogs 2 | Use auto-completion of file paths and keywords | `Autocompletion` | The commit message editor has no auto-completion. |
| Dialogs 2 | Timeout in seconds to stop the auto-completion parsing | `AutocompleteParseTimeout` | The same. |
| Dialogs 2 | Hide unchanged refs in Ref Compare List | `RefCompareHideUnchanged` | KoopaGit has no Ref Compare list. |
| General | Automatically check for newer versions every week | `VersionCheck` | KoopaGit has no update server. |
| Dialogs 3 | Language: | `tgit.projectlanguage` | KoopaGit has no spell checker. |
| Dialogs 3 | Overlay Icon: | `tgit.icon` | Upstream draws this icon over the taskbar buttons of the project's windows. Slint has no API for a taskbar overlay. |

`ShowOverlaysOnlyNonElevated` is implemented on Windows (2.3) and left out of the page on macOS
and Linux. The other options of the issue are implemented below.

#### 3.2 General

- Below "Extra PATH:" and the version line, a button `Show Environment Variables`. It writes
  `Git::environment()` of the dialog's `GitConfig`, as `NAME=value` lines sorted by name, to a
  temp file `environment.txt` (`tempfiles::new_file`). It makes the file read-only and opens it
  with `editor::open`, the alternative editor. When that fails, the notice bar shows
  `Could not get environment variables:` and the error.
- "Extra PATH:" stays a text field. It takes effect for the next KoopaGit window (1.3).

#### 3.3 Remote

- **Changed fields only.** `RemoteEdit` gains `changed`, a set of `RemoteField`. An edit adds its
  field. Selecting a remote clears the set. "Add New/Save" on a new remote marks every field.
  `write_remote` writes only the fields in the set:
  - `Url`: `remote.<n>.url`, skipped right after `git remote add`, which wrote it.
  - `PushUrl`, `PuttyKey` (Windows), `Tags`, `Prune`: their keys as today.
  - `PushDefault`: `remote.pushdefault`, with today's rule (set to this name, or unset when
    unchecked and it named this remote).
  - `Name` alone changes nothing on save. Rename has its own button.
- **Collision warning.** After each edit of the name, the dialog checks the Local `ConfigMap` with
  upstream's rule (above). When the name collides, the notice bar shows "This remote name
  collides with fetch refspec of other remotes\nPlease use another name" as a warning without
  buttons. It goes away when the name no longer collides. It does not block a save, as upstream.
  `ConfigMap` gains an iterator over its entries for this check.
- **Empty-list hint.** When the Remote page is shown with no remotes and an empty name, the
  notice bar shows "When you type the URL, the remote name will be automatically filled with
  "origin" if the remote name is empty, so you do not have to." as information without buttons.
  It goes away at the first edit on the page, or when another page is shown.
- **The tag question remembers.** The notice bar gets an optional check box (`NoticeBar` in
  `msgbox.slint` gains `check-text` and `checked`). The tag question shows it as "Don't show
  this message again". When it is ticked, the answer is stored as `TagOptNoTagsWarning`: 6 for
  Yes, 7 for No, as upstream stores it. Before asking, `save_remote` reads the stored value: 6
  answers Yes and 7 answers No, without the question. "Stored decisions: Clear" already removes
  the key.
- When notices compete, the notice bar shows the first of: a question, an error, the collision
  warning, the empty-list hint.

#### 3.4 Colors 1 and Colors 3: Restore Default

`Opt` gains `restorable: bool`. "Restore Default" removes the page's colour rows, as today, and
also the rows marked restorable. Removing a key shows its default. Marked rows:

- Colors 1: "Use local branch color for current branch" (`TortoiseProc\Graph\RevGraphUseLocalForCur`).
- Colors 3: "Line width" (`TortoiseProc\Graph\LogLineWidth`, 2) and "Node size"
  (`TortoiseProc\Graph\LogNodeSize`, 10).

"Dark theme" is not reset, as upstream. The keys are written at Apply or OK, as today.

#### 3.5 Git: Edit systemwide gitconfig

A button `Edit systemwide gitconfig`, before `View systemwide gitconfig`, opens the system config
file with `editor::open`. It is enabled when the file's path is known (`file_of(System)`) and the
current user can open it for writing. `View systemwide gitconfig` stays and is always enabled.
KoopaGit cannot raise its rights to edit a file owned by an administrator (Decision 5).

#### 3.6 Issue Tracker Config: logregex and Test

- `bugtraq.logregex` becomes a two-line field (`Kind::Multiline`) with an inherit check box.
  The settings row for multi-line text gains the inherit check box that one-line text rows have.
  Lines are joined with `\n` in git config.
- A button `Test` follows it. It is enabled when the level is not Effective or System and the
  field does not inherit.
- `Test` opens a window "Bugtraq Regex Tester - KoopaGit" (`BugtraqRegexTester` in a new
  `bugtraqtest.slint`, shown with `window::show`, not modal). It has:
  - "Sample text:": an editable text, filled with upstream's `IDS_SAMPLEBUGTRAQTESTMSG`.
  - "Message part expression:" and "Bug-ID expression:": one-line fields, filled from the
    field's first and second line. With a one-line value, the line goes into "Bug-ID
    expression:" and "Message part expression:" stays empty.
  - "Found Bug-IDs:": a read-only line with the IDs `BugTraq::find_ids` finds in the sample,
    joined with `, `. It updates on every edit. While an expression does not compile, the line
    shows the error instead.
  - OK and Cancel. OK writes the expressions back into the page's field (message part first,
    then Bug-ID, without an empty first line) and marks the key changed, so Apply saves it.
- Upstream highlights the IDs inside the sample. Slint's text editor cannot colour parts of its
  text, so KoopaGit lists them (Decision 6).
- The other inherit check boxes are already there (`git_text`). The three yes/no combos keep
  their empty entry for "not set", as upstream does.

#### 3.7 Saved Data

- **Action log.** "Max. lines in action log" is read by `actionlog::append` (1.2, 2.1). "Show" and
  "Clear" are enabled only while the file exists. Show opens it with `editor::open`, as today.
  Clear deletes it.
- **Log messages (Show log dialog)** stays disabled with count 0. Upstream's button is always
  disabled too. KoopaGit has no log cache to clear.
- **Authentication data.**
  - Windows: the count is the number of Windows credentials whose target matches `git:*`
    (`CredEnumerateW`). Clear deletes them (`CredDeleteW`). These are the credentials Git
    Credential Manager stores. The code lives in a Windows module of `koopagit-dialogs` behind
    `cfg(windows)`. `windows-sys` gains the `Win32_Security_Credentials` feature.
  - macOS and Linux: the row is marked unavailable. Credentials live in the git credential
    helper's own store (osxkeychain, libsecret, cache, store), and there is no way to list them
    all.

#### 3.8 Advanced

- The page lists upstream's 52 values, in upstream's order, with upstream's defaults (table
  below). It no longer lists every stored key.
- Each row shows the name and the value: the stored value, or the default when nothing is
  stored. A bool shows `true` or `false`. A DWORD shows a decimal number.
- An edit is checked as upstream checks it. A bool takes `true`, `false` or an empty text. A
  DWORD takes digits only or an empty text. Any other text is not stored, and the notice bar
  shows `Invalid value for <name>.` as an error.
- Apply and OK write each changed row. An empty text removes the key, so the default applies. A
  bool is stored as `1` or `0`, a DWORD as its decimal text, which is how `Settings::bool` and
  `Settings::dword` read them. A value equal to the current one is not written.
- A row whose value KoopaGit does not read is marked unavailable: disabled, with
  ` (not available in KoopaGit)` after the name. `KvRow` gains `enabled`.
- KoopaGit reads these entries today: `FetchVerbose`, `LogIncludeWorkingTreeChanges`,
  `NamedRemoteFetchAll`, `NumDiffWarning`, `ShortHashLengthForHyperLinkInLogMessage`. The build
  checks each entry with the reader test (3.9) and marks every other one unavailable.
  `VersionCheck` is unavailable here too.

| # | Name | Type | Default |
|---|---|---|---|
| 1 | AutoCompleteMinChars | DWORD | 3 |
| 2 | AutocompleteParseMaxSize | DWORD | 300000 |
| 3 | AutocompleteParseUnversioned | bool | false |
| 4 | AutocompleteRemovesExtensions | bool | false |
| 5 | BlockStatus | bool | false |
| 6 | CacheTrayIcon | bool | false |
| 7 | CacheSave | bool | true |
| 8 | ConflictDontGuessBranchNames | bool | false |
| 9 | CygwinHack | bool | false |
| 10 | Debug | bool | false |
| 11 | DebugOutputString | bool | false |
| 12 | DialogTitles | DWORD | 0 |
| 13 | DiffSimilarityIndexThreshold | DWORD | 50 |
| 14 | DownloadAnimation | bool | true |
| 15 | FetchVerbose | bool | true |
| 16 | FullRowSelect | bool | true |
| 17 | GroupTaskbarIconsPerRepo | DWORD | 3 |
| 18 | GroupTaskbarIconsPerRepoOverlay | bool | true |
| 19 | LogFontForFileListCtrl | bool | false |
| 20 | LogFontForLogCtrl | bool | false |
| 21 | LogTooManyItemsThreshold | DWORD | 1000 |
| 22 | LogIncludeBoundaryCommits | bool | false |
| 23 | LogIncludeWorkingTreeChanges | bool | true |
| 24 | LogShowSuperProjectSubmodulePointer | bool | true |
| 25 | MaxRefHistoryItems | DWORD | 5 |
| 26 | ModifyExplorerTitle | bool | true |
| 27 | Msys2Hack | bool | false |
| 28 | NamedRemoteFetchAll | bool | true |
| 29 | NoSortLocalBranchesFirst | bool | false |
| 30 | NumDiffWarning | DWORD | 10 |
| 31 | OverlaysCaseSensitive | bool | true |
| 32 | ProgressDlgLinesLimit | DWORD | 50000 |
| 33 | ReaddUnselectedAddedFilesAfterCommit | bool | true |
| 34 | RefreshFileListAfterResolvingConflict | bool | true |
| 35 | RememberFileListPosition | bool | true |
| 36 | SanitizeCommitMsg | bool | true |
| 37 | ScintillaDirect2D | bool | false |
| 38 | ShellMenuAccelerators | bool | true |
| 39 | ShortHashLengthForHyperLinkInLogMessage | DWORD | 7 (upstream: git's short hash length; KoopaGit's reader uses 7) |
| 40 | ShowContextMenuIcons | bool | true |
| 41 | ShowAppContextMenuIcons | bool | true |
| 42 | ShowListBackgroundImage | bool | true |
| 43 | ShowListFullPathTooltip | bool | true |
| 44 | SquashDate | DWORD | 0 |
| 45 | StyleCommitMessages | bool | true |
| 46 | StyleGitOutput | bool | true |
| 47 | TGitCacheCheckContentMaxSize | DWORD | 10240 |
| 48 | UseCustomWordBreak | DWORD | 2 |
| 49 | UseLibgit2 | bool | true |
| 50 | VersionCheck | bool | true |
| 51 | VersionCheckPreview | bool | false |
| 52 | Win8SpellChecker | bool | false |

#### 3.9 The reader test (`koopagit-dialogs/tests/settings_readers.rs`, new)

The test builds every page for every combination of `in_repo` and `is_windows`. It collects
each key a row saves (`Store::Reg`, `Store::Git`, `Store::ProgMode`, `Store::ProgPath`) and each
Advanced entry. For each key it decides:

- **Marked**: the row or entry is unavailable. It passes.
- **Read**: the key's exact string literal (`"Key"` or `r"Key"`, with `\\` for `\` in the plain
  form) appears in a source file of the workspace (`crates/**/*.rs`, `integrations/**/*.py`,
  `integrations/**/*.swift`). Files under `settings/`, files under a `tests/` folder, and
  everything from a file's first `#[cfg(test)]` line on do not count. It passes.
- **Read by a built name**: a small table in the test names a key prefix and the file that
  builds the name, such as `(r"Colors\BranchLine", "crates/koopagit-dialogs/src/log.rs")`. The
  key starts with the prefix and the file holds the prefix literal. It passes.
- **Another item's**: a table in the test lists keys whose reader belongs to another open
  item, each with the area: Dialogs 1 log display options, Colors 1 and 2 colours, TortoiseGitBlame
  options, TortoiseGitUDiff options, `EnableDragContextMenu`, `LanguageID`, `UseMailmap`,
  `DarkTheme`, `ShowGitexeTimings`, the `bugtraq.provider*` keys (Issue Tracker Integration).
  It passes. The test fails when a key in this table is now read, so the table shrinks as those
  items land.
- Anything else fails, and the message names the page, the label and the key.

The build fills the two tables from what the test finds at the time. It does not add a key of
this item's scope to the "another item's" table.

### Part 4: documentation (`docs/divergences.md`)

In the "Settings dialog" table:

- A row "Options KoopaGit does not use": they stay on their page, disabled, with " (not
  available in KoopaGit)". It lists the options of 3.1 and the Advanced entries with their
  reasons.
- The "Icon Overlays" row adds "Disable status cache for elevated processes" to the options left
  out on macOS and Linux.
- A row "Saved Data: Authentication data": Windows clears the `git:*` credentials only, because
  KoopaGit stores no `TortoiseGit\Auth` keys or Subversion auth. On macOS and Linux it is not
  available.
- A row "Saved Data: action log": only the progress dialog writes it. The time line is
  `YYYY-MM-DD - HH:MM:SS`, not the user's locale format. The file sits beside `settings.ini`.
- A row "Git: Edit systemwide gitconfig": enabled only when the file can be written. No
  elevation.
- A row "Bugtraq Regex Tester": IDs are listed under the sample, not highlighted in it. OK marks
  the field changed, so Apply saves it. Upstream's does not, and a Test result alone is lost.
- A row "Advanced": the page lists upstream's set. Entries KoopaGit does not read are disabled.
- The "Small UI differences" row: "Don't show this message again" is a check box in the notice
  bar. Hints and warnings show in the notice bar, not in balloons.

### Tests

- `ProjectConfig`: a key at Local beats Project. Project beats Global. Global applies when
  neither has it. A bare repository reads `HEAD:.tgitconfig`. A bare repository without it has
  an empty Project map.
- `GitConfig::get(Effective, .., true)` agrees with `ProjectConfig::get` for keys set at each
  level.
- Commit dialog: `tgit.logminsize` and `tgit.warnnosignedoffby` set only in `.tgitconfig` are
  honoured. The existing live commit tests show where to add this.
- `actionlog::append`: the block format; a file over the cap keeps the newest lines; a block
  longer than the cap keeps no old line and is written whole, as upstream; 0 writes nothing.
- The launcher's PATH step: a folder from `MSysGitExtra` is appended once, and not again when
  present. Test the pure function that builds the new value.
- `Git::environment()` holds each variable `Git::command` sets.
- `BugTraq::find_ids`: one expression with and without groups, two expressions, an expression
  that does not compile, and upstream's sample text.
- Remote page: a change of only the push URL writes only `remote.<n>.pushurl`. The collision
  rule against `remote.*.fetch` and `svn-remote.*` values, and the skip of the remote's own
  `fetch`. The hint shows on an empty list. A stored `TagOptNoTagsWarning` of 6 answers Yes
  without a question.
- Restore Default on Colors 1 and Colors 3 removes the extra keys and leaves `DarkTheme`.
- Advanced: an entry never stored shows its default. `true` on a bool stores `1`. An empty text
  removes the key. `abc` on a DWORD is refused.
- The sync offset: a pure function from `(seq, y, enabled)` to the new `y`.
- Overlays: with `recurse_submodules`, a submodule with a changed file makes its parent folder
  modified. Without it, the parent stays normal.
- The reader test (3.9).

## Out of scope

- The other options the issue's notes name: Log display options (Dialogs 1), Blame and UDiff
  options, merge-tool and unified-diff-viewer settings, `ConfirmKillProcess`,
  `ShowGitexeTimings`, `AutoCloseGitProgress`.
- Readers for the Advanced entries KoopaGit marks unavailable.
- The Credential, Issue Tracker Integration and Icon Set pages, which stay stubs.
- Logging git commands that do not run in the progress dialog.
- Passing `/seq` from KoopaGit's own menus.

## To-dos

None.

## Decisions

### Decision 1: Which unread options are implemented, and which are marked unavailable?

- **Implement every one.** Needs auto-completion in the commit editor, a spell checker, a Ref
  Compare list, sounds and an update server. Each of these is a feature of its own.
- **Implement what KoopaGit has a place for, mark the rest.** `MSysGitExtra`,
  `SyncDialogRandomPos` with `/seq`, `TGitCacheRecurseSubmodules`, `ShowOverlaysOnlyNonElevated`
  (Windows), `TagOptNoTagsWarning`, `MaxLinesInLogfile` and Show Environment Variables are
  implemented. `NoSounds`, `Autocompletion`, `AutocompleteParseTimeout`,
  `RefCompareHideUnchanged`, `VersionCheck`, `tgit.projectlanguage` and `tgit.icon` are marked.
- **Mark every one.** Least work, but it leaves options marked that KoopaGit can honour easily.

**Recommended:** implement what KoopaGit has a place for, mark the rest.
**Chosen:** implement what KoopaGit has a place for, mark the rest.
**Why:** each marked option controls a feature KoopaGit does not have, and
`docs/divergences.md` already records most of those features as missing. Each implemented one has
a clear reader in code KoopaGit already has.

### Decision 2: In which order are the levels read for project properties?

- **Effective first, then `.tgitconfig`** (today's `bugtraq()` rule). A global value hides the
  project's value.
- **Local, then `.tgitconfig`, then global and system** (upstream's order).

**Recommended:** Local, then `.tgitconfig`, then global and system.
**Chosen:** Local, then `.tgitconfig`, then global and system.
**Why:** a project sets `tgit.*` and `bugtraq.*` in `.tgitconfig` for everyone who clones it.
Upstream lets that beat each user's global config. #44 kept the old rule only to change nothing
there, not as a decision. The Settings dialog's Effective view uses the same order, so it shows
what the Commit dialog will use.

### Decision 3: What does the action log record?

- **Every git command KoopaGit runs**, as the issue's text says. This includes the many read-only
  queries behind each dialog and overlay. The 4000-line cap would fill with status queries in
  minutes.
- **What the progress dialog runs**: the command lines and their output, as upstream's
  `CProgressDlg` writes them.

**Recommended:** what the progress dialog runs.
**Chosen:** what the progress dialog runs.
**Why:** TortoiseGit is the spec, and its action log is a record of the operations a person
started. Every mutating operation in KoopaGit runs in the progress dialog.

### Decision 4: How is an unavailable option shown?

- **Hidden.** The page no longer matches upstream's layout, and a person who looks for an option
  cannot tell that KoopaGit dropped it.
- **Disabled, with " (not available in KoopaGit)" after the label.** The page keeps upstream's
  rows, and the reason is in `docs/divergences.md`.

**Recommended:** disabled, with the suffix. Options that only exist on another platform are
left out of the page, as the Putty Key field already is.
**Chosen:** disabled, with the suffix. Options that only exist on another platform are left out
of the page, as the Putty Key field already is.
**Why:** it keeps upstream's pages and says plainly that a control does nothing. A
platform-only option has no meaning on the other platforms at all.

### Decision 5: How does "Edit systemwide gitconfig" work without elevation?

- **Run the editor with administrator rights** (`sudo`, `pkexec`, UAC). Every platform does this
  differently, and the alternative editor is a GUI program run as root.
- **Enable the button only when the user can write the file.**

**Recommended:** enable the button only when the user can write the file.
**Chosen:** enable the button only when the user can write the file.
**Why:** it is safe on every platform and needs no platform code. "View systemwide gitconfig"
stays for everyone else.

### Decision 6: How does the Bugtraq Regex Tester show its matches?

- **Highlight them in the sample**, as upstream. Slint's `TextEdit` cannot colour parts of its
  text, so this would need a custom text view.
- **List them under the sample**, in a "Found Bug-IDs:" line.

**Recommended:** list them under the sample.
**Chosen:** list them under the sample.
**Why:** it answers the same question, "which IDs does this expression find", with the widgets
KoopaGit has.

### Decision 7: What does the Advanced page list?

- **Every stored key** (today). An option that was never stored cannot be set.
- **Upstream's fixed 52 values with defaults, unread ones disabled.**
- **Only the values KoopaGit reads.** Shorter, but it no longer matches upstream's page.

**Recommended:** upstream's 52 values, unread ones disabled.
**Chosen:** upstream's 52 values, unread ones disabled.
**Why:** it matches upstream's page, lets a person set an option that was never stored, and
follows the same rule as Decision 4 for the values KoopaGit does not read.

### Decision 8: Where does the "Don't show this message again" box for the tag question go?

- **A modal message box with a check box** (`msgbox::ask_with_check`). The Settings dialog asks
  all its questions in the notice bar because Slint cannot nest modal loops.
- **A check box in the notice bar.**

**Recommended:** a check box in the notice bar.
**Chosen:** a check box in the notice bar.
**Why:** it keeps the Remote page's questions in one place and adds one optional property to the
shared `NoticeBar`.
