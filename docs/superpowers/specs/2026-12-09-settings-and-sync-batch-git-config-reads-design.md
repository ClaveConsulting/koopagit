# Settings and Sync: batch git config reads, debounce the Remote Branch refresh, fix settings.ini key escaping and Clear side effects

Issue: #44

## Goal

Opening Settings and using Sync no longer start a git process per key or per keystroke. The
settings store reads back every key and value it writes.

1. The Settings dialog reads git config with one `git config --list -z` per level, keeps the
   result for the session, and fills each page the first time it is shown. The commit-side
   lookups (`Repo::bugtraq`, `Repo::tracking_branch`, `Repo::push_target`,
   `Repo::user_identity`) read the config once per call.
2. Typing in the Sync dialog's Remote Branch box refreshes the lists 1000 ms after the last
   keystroke, as TortoiseGit does. Every refresh runs on a worker thread, and results of an older
   refresh are dropped.
3. A settings.ini key that holds `=`, a line break or leading or trailing spaces reads back. A
   value keeps its leading and trailing spaces and tabs. Settings files written before this
   change load as they do today.
4. Two KoopaGit processes that save at the same time keep each other's keys.
5. A Saved Data "Clear" button writes only the keys it clears. Other edits of the session stay
   unsaved, so Cancel still discards them.

## What is wrong today

Line numbers are from commit 50f3254.

- `crates/koopagit-dialogs/src/settings/mod.rs:167-203` calls `load_git` for every git page when
  the dialog opens. `load_git` (`:210-222`) runs one `git config --get` per option, and two when
  the project file is the fallback. That is roughly 40 to 60 processes on the UI thread before
  the window appears. Each scope click (`set_scope`, `:224`) repeats it for that page.
  `select_remote` (`:852-874`) runs 7 more.
- `crates/koopagit-core/src/bugtraq.rs:70-102` runs up to 2 processes for each of 7 keys.
  `remote.rs:39-63` (`tracking_branch`, `push_target`) runs up to 6, and `commit.rs:207-215`
  (`user_identity`) runs 2.
- `crates/koopagit-dialogs/src/sync.rs:296-355` (`refresh`) runs synchronously on the UI thread:
  repository discovery, two logs, a merge base, two changed-file lists and a remote-branch
  listing. `crates/koopagit-ui/ui/sync.slint:185` calls it on every keystroke in the Remote
  Branch box (`edited => { root.refs-changed(); }`).
- `crates/koopagit-core/src/settings.rs:235-256` (`read_values`) splits each line at the first
  `=` and trims both sides. Per-repository keys embed the work tree path (`workdir_key`,
  `:259`), so a path with `=` in it does not read back. Leading and trailing whitespace of a
  value is lost.
- `settings.rs:94-141` (`save`) reads the file, merges this copy's changes and renames a temporary
  file over it. Two processes that do this at the same time can each read the old file, and the
  second rename drops the first one's keys.
- `settings/mod.rs:333-364` (`clear`) ends with `self.settings.save()`. That writes every
  registry edit of the session, not only the cleared keys, so a later Cancel cannot discard them.

## How TortoiseGit does it

- `CGitSettings` reads each value from libgit2's config snapshot in memory. No process is started
  per key.
- `CSyncDlg::OnCbnEditchangeComboboxex` (`src/TortoiseProc/SyncDlg.cpp`, for the URL and Remote
  Branch boxes) restarts a 1000 ms timer (`IDT_INPUT`) on each edit. When the timer fires,
  `OnTimer` calls `FetchOutList(true)`.
- Settings live in the registry. The registry stores any key and value, and writes of different
  values do not overwrite each other.

## Design

### A batched config read (`koopagit-core`, `gitconfig.rs`)

A new type `ConfigMap` holds the result of one `git config --list -z`.

- **Parsing.** `ConfigMap::parse(&str)` splits the output at NUL. Each entry is split at its
  first `\n` into the key and the value. An entry without `\n` is a key without a value, and its
  value is the empty string (as `git config --get` prints). Trailing `\n` characters of a value
  are removed, as `GitConfig::get` does today. When a key appears more than once, the last value
  wins, as `git config --get` does.
- **Lookup.** `ConfigMap::get(&self, key) -> Option<&str>`. Git lists section and variable names
  in lower case and keeps the subsection's case. Lookup does the same with the asked key: the
  part before the first `.` and the part after the last `.` are lower-cased, and the part between
  is kept. A key without a `.` is never found. So `core.sshCommand` finds `core.sshcommand`, and
  `remote.MyFork.url` does not find `remote.myfork.url`, as with git.
- `ConfigMap::non_empty(&self, key) -> Option<String>` returns the trimmed value, or `None` when
  it is missing or empty. It replaces the trim-and-filter that `Repo::config_get` and
  `bugtraq.rs` do today.
- `GitConfig::list(&self, scope) -> ConfigMap` runs `git config <scope args> --list -z` with the
  same arguments and environment as `GitConfig::get`. Effective has no scope argument, so git
  merges every level. When git fails (for example, the level's file does not exist), the map is
  empty, as `get` returns `None` then.
- `GitConfig::get` stays for single reads and for tests. Its behaviour does not change.
- `Repo::config_list(&self) -> ConfigMap` runs `git config --list -z` in the work tree (the
  effective configuration).

### The Settings dialog (`koopagit-dialogs`, `settings/mod.rs`)

- **A cache per level.** `State` gets a map from `ConfigScope` to `ConfigMap`. A level is read the
  first time a page needs it. A page's value for a key at a level comes from that level's map.
  For Effective on a page with `honor_project`, a key missing from the Effective map is looked
  up in the Project map, which is read the first time that happens. This is the same rule as
  `GitConfig::get(scope, key, true)`.
- **Pages fill when they are shown.** `State::new` no longer calls `load_git` for every git page.
  The page shown first, and every page the user selects later, is filled the first time it
  becomes current. `GitPage` records whether it is filled. The rule "with no identity at all,
  start the Git page on the Global level" runs when the Git page is filled for the first time.
  It still reads `user.name` and `user.email` from Effective.
- **The remote list loads when the Remote page is shown.** `reload_remotes(None)` moves from
  `State::new` to the first time the Remote page becomes current. `select_remote` reads its 7
  keys from the Local map.
- **When the cache is dropped.**
  - A click on a level ("Config source") reads that level again before the page shows it, so an
    edit made in an editor through an "Edit ..." button shows up. This is one process per click.
  - Every write through `GitConfig` drops the whole cache: `apply` (git pages and
    `apply_network`), `save_remote`, `rename_remote` and `remove_remote`. The next read loads the
    level again.
- With this, opening the dialog on a page without git options starts `git --version` and no
  config read. Opening it on the Git page starts at most one Effective read and one Global read.

### The commit-side lookups (`koopagit-core`)

- `Repo::bugtraq` reads `config_list()` once. A key whose value is empty there falls back to
  `.tgitconfig` when the file exists, as today. That file is read once, with
  `git config --file <path> --list -z`, the first time a key falls back. At most 2 processes, down
  from 14.
- `Repo::tracking_branch` and `Repo::push_target` read `config_list()` once per call and take
  every key from that map. A new function `tracking_branch_in(&ConfigMap, local)` holds the
  shared rule, so `push_target` does not read twice. Missing and empty values count as unset, as
  with `config_get` today. 1 process, down from up to 6.
- `Repo::user_identity` reads `config_list()` once. 1 process, down from 2.
- `Repo::config_get` stays as it is. The other single-key callers (`pullfetch.rs`, `push.rs`,
  `remote_util.rs`, `subadd.rs`, `sync.rs:658`) read one or two keys and are not changed here.

### The Sync dialog (`sync.rs`, `sync.slint`)

- **Typing waits.** In `sync.slint`, the Remote Branch box's `edited` calls a new callback
  `remote-branch-edited()` instead of `refs-changed()`. Its `selected` still calls
  `refs-changed()`. In `sync.rs`, `remote-branch-edited` restarts a single-shot
  `slint::Timer` of 1000 ms. When the timer fires, it calls `refresh`. Every other trigger (F5,
  the Local Branch and URL combos, the end of a git run, the file-list menu's refresh) calls
  `refresh` at once, as today.
- **The work runs on a worker.** `refresh` stays the one entry point every caller uses. On the UI
  thread it only reads the inputs: the local branch name (the `local-branches` entry at
  `local-index`), the URL text and the Remote Branch text, trimmed. It submits them to a
  `worker::LatestWorker`, the same type the Log and diff windows use.
- **The worker computes a snapshot.** A new function in `sync.rs`,
  `compute_refresh(workdir, request, is_stale) -> Option<RefreshResult>`, does what `refresh`
  does today without touching the window: `Repo::discover`, whether the URL is a named remote,
  whether its tracking ref exists, the incoming and outgoing commits, the merge base, both
  changed-file lists, the remote-branch list for the URL, and the repository state and HEAD id.
  It checks `is_stale` between these steps and returns `None` when a newer request was
  submitted. A failed discovery also returns `None`, and the window keeps its lists, as today.
- **The UI thread applies it.** The result sets the out summary, both commit lists (selection
  and menu cache reset), both change lists, the Remote Branch items and `repo_state`, as
  `refresh` does today. `ChangeList::fill` is split: the worker gets the changed files, and a new
  `ChangeList::show(files, revs)` builds the rows on the UI thread. `LatestWorker` drops a result
  whose request is no longer the newest, so a slow refresh never overwrites a newer one.
- **Opening the dialog.** The first refresh also runs on the worker, so the window shows before
  the lists fill. The first result that arrives selects the Out tab when it has outgoing commits,
  as the dialog does today right after its synchronous first refresh. Later results never change
  the tab.
- Pull, Push and the other actions still read their options on the UI thread when clicked
  (`options(&d, &repo)`). That is one read per click, not per keystroke, and it does not change.

### The settings file (`koopagit-core`, `settings.rs`)

- **Format 2.** `save` writes the header line
  `# KoopaGit settings (TortoiseGit registry values), format 2`, then one `key = value` line per
  key, as today.
- **Keys.** In a format 2 file, a key is written with percent escapes for these characters only:
  `%` (`%25`), `=` (`%3D`), every control character below U+0020 (for example `%0A`, `%0D`,
  `%09`), a `#` or `;` at the start of the key (`%23`, `%3B`), and a space at the start or end of
  the key (`%20`). Every other character, including `\`, is written as it is. So
  `LogDialog\NumberOfLogs` still reads as it does in the file.
- **Values.** The escapes stay as they are (`\\`, `\n`, `\r`), and two are added: `\t` for a tab,
  and `\s` for a space at the start or end of the value. A space inside the value is written as
  it is. Old files hold no `\s` or `\t` escapes, because the old writer doubled every backslash,
  so this change does not alter how their values read.
- **Reading.** A line is split at its first `=`. Both sides are trimmed, as today. The value is
  then unescaped. The key is percent-decoded only when the file's first line that is not empty is
  the format 2 header. In a file without that header, keys are read exactly as today, so a key
  that holds a literal `%3D` in an old file keeps it.
- **Saving an old file.** `save` reads the file with the rules of the format it has, merges, and
  writes format 2. The first save after the update converts the file, and every key keeps its
  value.
- **The lock.** `save` opens `<settings file name>.lock` in the same directory (created when
  missing, never deleted) and holds an exclusive lock on it with `std::fs::File::try_lock` from
  before it reads the file until after the rename. When the lock is taken, it tries again every
  20 ms. After 5 seconds it fails with an error that says the settings file is locked by another
  KoopaGit process, and nothing is written. The operating system releases the lock when a
  process ends, so a crashed process never leaves a lock behind. `load` takes no lock, because
  the rename is atomic. The temporary file, the kept permissions and the merge of only changed
  keys stay as they are.

### Clear on the Saved Data page

- `Settings` gets `save_where(&mut self, pick: impl Fn(&str) -> bool) -> Result<()>`. It does
  what `save` does, but merges only the changed or removed keys for which `pick` is true. After
  it, the stored baseline is the file as written. The copy's values are that file plus this
  copy's changes that were not picked, so they are still unsaved. `save()` becomes
  `save_where(|_| true)`.
- `State::clear` removes the keys as today and then calls `save_where` with a test that matches
  only the cleared target's keys: the URL history prefixes, the `History\commit` keys, the
  `TortoiseProc\ResizableState` prefix or the stored-decision keys. Clearing temporary files, the
  log cache or authentication data does not save the settings at all.
- `reg_dirty` is not changed by a Clear. Other edits stay pending: OK or Apply writes them, and
  Cancel discards them.

### `docs/divergences.md`

The build changes the "Settings store" row (line 31). The KoopaGit column gets, after "HKLM
policy masks are not read.": "Keys that hold `%`, `=`, control characters or edge spaces are
percent-escaped in the file (format 2). Saves hold a lock file, `settings.ini.lock`, so two
processes do not lose each other's keys." No other row changes, because the Sync delay and the
batched config read match TortoiseGit.

### Tests

In `koopagit-core`:

1. **Batched read equals per-key read** (`gitconfig.rs`). In the isolated repository of the
   existing tests, set keys at Local, Global and Project: a camel-case key (`core.sshCommand`), a
   subsection with upper case (`remote.MyFork.url`), a key set twice in one file, a key without
   a value (written into the file by hand), an empty value and a value with spaces inside. For
   every level and for Effective with and without `honor_project`, `ConfigMap` lookups through
   the dialog's rule return the same as `GitConfig::get` for each key, and for a key that is not
   set.
2. **Parsing** (`gitconfig.rs`): `ConfigMap::parse` on fixed `-z` output with a value-less key, a
   repeated key, a value with an inner newline and empty output.
3. **Escaping round trip** (`settings.rs`). Keys with `=`, `%`, `%3D` as text, a line break, a
   tab, a leading `#`, a leading `;` and leading and trailing spaces, and a per-repository key
   built with `workdir_key` from a path holding `=`. Values with leading and trailing spaces and
   tabs, a lone space, an inner `=`, `\`, `\s` as text, and line breaks. Each saves, loads in a
   new `Settings` and reads back equal.
4. **Old files keep loading** (`settings.rs`). A file written in today's format, without the
   format 2 header, holds `LogDialog\NumberOfLogs = 100`, a value with `\\` and `\n`, and a key
   with a literal `%3D`. It loads with the same keys and values as today. After one `save`, the
   file has the format 2 header and loads with the same keys and values again.
5. **The lock** (`settings.rs`). The test locks `s.ini.lock` itself, starts a `save` on a thread
   and checks that the file is unchanged after 200 ms. After the test unlocks, the save finishes
   and the key is in the file. A second test runs 8 threads that each load, set their own key and
   save 20 times. The file ends with all 8 keys.
6. **`save_where`** (`settings.rs`). A copy with two changed keys saves only one of them. The file
   holds only that one, the copy still holds both, and a following `save()` writes the second.
7. **Commit-side lookups** (`bugtraq.rs`, `remote.rs`, `commit.rs`). In a temporary repository:
   `bugtraq` reads keys from the local config and falls back to `.tgitconfig` for an empty one;
   `push_target` follows `branch.<b>.pushremote`, then `remote.pushdefault`, then the tracked
   branch; `user_identity` returns the configured name and email.

In `koopagit-dialogs`:

8. **Clear does not save other edits** (`settings/mod.rs`, next to `saved_data_counts_and_clear`).
   Change a registry option, then Clear the URL history. Loading the settings file again shows
   the history gone and the option unchanged. After `apply`, the file holds the option.
9. **Pages fill on first show** (`settings/mod.rs`). After `State::new` with a requested page that
   has no git options, no git page is filled. After going to the Git page it is filled, and its values equal
   `GitConfig::get` for each key. The existing tests in this file keep passing.
10. **Sync refresh off the UI thread** (`sync.rs`). `compute_refresh` on a temporary repository
    with a local branch one commit ahead of its tracking ref returns one outgoing commit, the
    changed file, and the remote branch in the list. With `is_stale` returning true, it returns
    `None`.
11. **Sync typing** (`tests/keyboard_remote.rs`). Typing in the Remote Branch box calls
    `remote-branch-edited` once per keystroke and does not call `refs-changed`. The existing F5
    and Enter tests keep passing.

## Out of scope

- Refreshing when the URL box is edited. TortoiseGit does this with the same 1000 ms timer, but
  KoopaGit's URL box does not refresh on typing today. It can follow as its own item.
- TortoiseGit's "waiting for input" text in the Out list while the timer runs.
- The other single-key `config_get` callers listed above.
- Reading config through gix (Decision 1).

## To-dos

None.

## Decisions

### Decision 1: What reads the config in one go?

- **One `git config --list -z` per level.** One process per level, parsed into a map.
- **gix's config snapshot.** No process, read from the `gix::Repository` that `Repo` already
  holds.

**Recommended:** one `git config --list -z` per level.
**Chosen:** one `git config --list -z` per level.
**Why:** git resolves includes, `includeIf`, `GIT_CONFIG_GLOBAL` and the other environment
variables exactly as the git commands KoopaGit runs, so the batched read returns what the per-key
read returned. The `gix::Repository` in `Repo` takes its config snapshot when it opens, so it
would miss config written by git commands the same dialog ran later. One process per level is
already 20 to 60 times fewer.

### Decision 2: When does the Settings dialog read a level again?

- **On every click of that level, and after every write.** One process per click.
- **Only after a write.** No process on a click when the level is cached.

**Recommended:** on every click of that level, and after every write.
**Chosen:** on every click of that level, and after every write.
**Why:** today a click re-reads git, so a file changed through an "Edit ..." button shows up. One
process per click keeps that and still removes the 10 to 20 processes per click.

### Decision 3: How are settings.ini keys escaped?

- **Percent escapes for a few characters, decoded only in files with a format 2 header.**
- **Backslash escapes, as for values.** Keys use `\` between sub-keys, and UNC paths in keys hold
  `\\`, so every key would need its backslashes doubled. Old files would read differently.
- **Percent escapes in every file, with no header.** An old key that holds a literal `%3D` or
  `%25` would read differently.

**Recommended:** percent escapes, decoded only in files with a format 2 header.
**Chosen:** percent escapes, decoded only in files with a format 2 header.
**Why:** keys keep their readable `Sub\Key` form, and every old file loads exactly as today. The
first save converts the file.

### Decision 4: How do values keep leading and trailing whitespace?

- **Escape edge spaces as `\s` and tabs as `\t`.** The reader can keep trimming.
- **Strip exactly one space after `=` and nothing else.** A hand-edited `key=value` or a line
  with trailing spaces would read differently.

**Recommended:** escape edge spaces as `\s` and tabs as `\t`.
**Chosen:** escape edge spaces as `\s` and tabs as `\t`.
**Why:** the whitespace is visible in the file, hand edits keep working, and old files never hold
these escapes.

### Decision 5: How do two saving processes keep each other's keys?

- **An OS lock on a sibling `settings.ini.lock` with `File::try_lock`,** retried for up to 5
  seconds.
- **A lock file created with `create_new`,** deleted after the save, with a rule for stale files.

**Recommended:** an OS lock on `settings.ini.lock`.
**Chosen:** an OS lock on `settings.ini.lock`.
**Why:** the operating system releases the lock when a process ends, so no stale lock can block
saves. `File::lock` and `File::try_lock` are in std since Rust 1.89, and the workspace requires
1.92, so no new dependency is needed. The lock is on a separate file because the settings file
itself is replaced by the rename.

### Decision 6: How does Clear write only the cleared keys?

- **`Settings::save_where`,** a save that merges only the picked keys and keeps the rest unsaved.
- **Load a fresh copy from disk, remove the keys there and save it,** then remove them from the
  session's copy too.

**Recommended:** `Settings::save_where`.
**Chosen:** `Settings::save_where`.
**Why:** it reuses the merge and lock of `save`, and the session's copy stays consistent with the
file afterwards. A second copy would need its own baseline kept in step with the first.

### Decision 7: How long does the Sync dialog wait after a keystroke?

- **1000 ms,** as TortoiseGit's `IDT_INPUT` timer.
- **300 ms,** which feels faster.

**Recommended:** 1000 ms.
**Chosen:** 1000 ms.
**Why:** it matches TortoiseGit, and since the work now runs on a worker, the wait does not block
the window.

### Decision 8: Does the Sync dialog's first refresh still run before the window shows?

- **No, it runs on the worker too.** The first result picks the Out tab when there are outgoing
  commits.
- **Yes, synchronously, as today.** Only later refreshes go to the worker.

**Recommended:** no, it runs on the worker too.
**Chosen:** no, it runs on the worker too.
**Why:** the first refresh is the most expensive one, and running it on the worker lets the window
show at once. The first-result rule keeps today's choice of tab.
