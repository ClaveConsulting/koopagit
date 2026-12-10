# File managers: re-query badges when a KoopaGit operation finishes

Issue: #70

## Goal

After a KoopaGit dialog changes the working tree or the index, Explorer, Finder and Nautilus
show the new overlays without the person pressing refresh.

1. When a command that can change the working tree or the index ends, `koopagit-proc` tells the
   platform's file manager which working tree changed.
2. Each extension drops the statuses it keeps for that working tree and asks again.
3. Read-only commands (log, diff, blame, settings and the other viewers) send nothing.
4. The choice of "which commands notify, for which working tree, and which paths" is pure Rust
   with unit tests. The code that talks to the OS sits behind `cfg(target_os)` in its own
   modules of `koopagit-proc`. `koopagit-core` gains no OS dependency.

#37 (bounded caches in Nautilus and Finder) and #38 (expiring Explorer cache) are merged. Line
numbers below are from `main` at e813605.

Today nothing tells an extension that a file changed. Nautilus and Finder reuse a folder's
listing for 2 s (`STATUS_TTL`) and are then asked again only when the file manager itself asks.
After a commit, the files on disk do not change, so the file managers do not ask again, and the
old badges stay until the person refreshes or leaves and re-enters the folder. Explorer keeps
the last path's overlay for 1 s (`crates/koopagit-explorer/src/com.rs:118-161`) and has the same
problem.

## Upstream behaviour (TortoiseGit)

From `src/Utils/ShellUpdater.cpp`:

- `CShellUpdater::AddPathForUpdate(path)` sets the named auto-reset event
  `TortoiseGitCacheInvalidationEvent` and adds the path to a list. The shell extension clears its
  in-process status cache when it finds the event set.
- `Flush()` runs from the singleton's destructor, so at process exit. It calls `UpdateShell()`:
  set the event again, remove duplicate paths, send `SHChangeNotify(SHCNE_UPDATEITEM,
  SHCNF_PATH | SHCNF_FLUSHNOWAIT, path)` for each path that is not a folder, and send
  `TGITCACHECOMMAND_CRAWL` for each path's folder to TGitCache through its pipe.
- Commands add the paths they acted on. For example, `RevertProgressCommand::Run` adds
  `m_targetPathList`, the reverted files.

KoopaGit has no TGitCache. Nothing crawls a working tree and reports what changed, so the launcher
must tell the extensions about the whole working tree. This is recorded in `docs/divergences.md`
(Part 6).

## Design

### Part 1: which commands notify, for which working tree (pure logic)

New module `crates/koopagit-proc/src/refresh.rs`, declared in `main.rs`.

```rust
/// The commands whose dialogs can change the working tree or the index.
pub const NOTIFYING: &[&str] = &[ ... ];

/// The working tree the file managers must re-query after `command` ends, if any.
pub fn refresh_root(command: &str, workdir: Option<&Path>, first_path: Option<&Path>, cwd: &Path)
    -> Option<PathBuf>;

/// The paths Explorer is told about: see Part 2.
pub fn explorer_items(root: &Path, paths: &[PathBuf]) -> Vec<PathBuf>;

/// Up to `limit` folders under `root`, breadth-first, see Part 2.
pub fn folders_under(root: &Path, limit: usize) -> Vec<PathBuf>;
```

**`NOTIFYING`** holds exactly these 29 command names (the dispatched name, after the unknown-command
fallback to `about`):

`add`, `bisect`, `branch`, `cleanup`, `commit`, `conflicteditor`, `dropcopyadd`, `dropmove`,
`ignore`, `importpatch`, `merge`, `pull`, `rebase`, `remove`, `rename`, `repocreate`,
`repostatus`, `resolve`, `revert`, `stashapply`, `stashpop`, `stashsave`, `subadd`,
`subupdate`, `svndcommit`, `svnignore`, `svnrebase`, `switch`, `sync`.

Every other command sends nothing. That includes the viewers (`log`, `reflog`, `refbrowse`,
`repobrowser`, `revisiongraph`, `blame`, `diff`, `prevdiff`, `showcompare`, `cat`), the
commands that change only refs or remotes (`fetch`, `push`, `tag`, `subsync`, `svnfetch`,
`lfslock`, `lfsunlock`, `lfslocks`), the commands that create a new folder (`clone`,
`newworktree`, `dropnewworktree`, `worktreelist`) and the rest (`settings`, `about`, `help`,
`rtfm`, `export`, `formatpatch`, `sendmail`, `requestpull`, `daemon`, `pgpfp`, `updatecheck`,
`commitisonrefs`, `firststart`, `inaccessible`, `autotexttest`).

**`refresh_root`** returns `None` for a command not in `NOTIFYING`. Otherwise:

- With a repository (`workdir` is `Some`), the root is that working tree. With `/submodule` the
  launcher already opened the superproject, so the root is the superproject's working tree, and
  the submodules inside it are covered.
- `repocreate` has no repository when it starts. Its root is `first_path` when given (made
  absolute against `cwd`), else `cwd`: the folder `fileops::repocreate` initialises.
- Any other command without a repository (for example `importpatch` that asks for one) gives
  `None`.

A notifying command notifies however it ends: OK, cancel, an error or a failed git run. A failed
merge or rebase leaves conflicts, and one extra re-query after a cancel costs little.

**In `main.rs`**, the root is computed before `dispatch` runs, from the opened repository's
working tree (or `None`), the first entry of `main`'s `paths` list (already made absolute against
`cwd`), and `cwd`. A copy of that `paths` list, taken before it moves into the `Context`, is what
`explorer_items` gets. After `dispatch` returns, and
before the exit code or the error message box is handled, `main` calls
`notify::changed(&root, &paths)` (Part 2) when the root is `Some`. The early returns before
`dispatch` (no working tree found, bad arguments) send nothing.

### Part 2: the notification, per platform (`crates/koopagit-proc/src/notify/`)

`notify/mod.rs` exposes one function, `pub fn changed(root: &Path, paths: &[PathBuf])`. It runs
the platform code on a new thread and waits for it at most 2 seconds, so a hung session bus or
shell never keeps the launcher from exiting. Every error is ignored: a missing file manager, a
missing bus or an extension that is not loaded is normal. The platform code sits in
`notify/windows.rs` (`cfg(target_os = "windows")`), `notify/macos.rs`
(`cfg(target_os = "macos")`) and `notify/linux.rs` (`cfg(target_os = "linux")`). Other targets
do nothing.

**Windows** (`windows-sys` 0.61, as `koopagit-dialogs` uses, with `Win32_Foundation`,
`Win32_System_Threading` and `Win32_UI_Shell`):

1. `CreateEventW(null, FALSE, FALSE, "KoopaGitCacheInvalidationEvent")`, `SetEvent`,
   `CloseHandle`. This is upstream's auto-reset event under KoopaGit's name. When no Explorer
   extension holds the event, it vanishes on `CloseHandle`, which is fine.
2. `SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW | SHCNF_FLUSHNOWAIT, item, null)` for each
   path of `explorer_items(root, paths)`.
3. `SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_PATHW | SHCNF_FLUSHNOWAIT, folder, null)` for the root,
   for each folder of `explorer_items` and for each folder of `folders_under(root, 1000)`, each
   folder once.

`explorer_items(root, paths)` (pure, no file-system access): the root, each path of `paths` that
is inside the root (the root itself included), and every folder between such a path and the
root. A path outside the root is skipped. The result has no duplicates and is sorted.
`SHCNE_UPDATEITEM` on an item refreshes its own overlay where it is shown. `SHCNE_UPDATEDIR` on a
folder makes the Explorer windows that show it read its entries again, so their overlays are
asked for again. Overlays are recursive, so every folder between a changed file and the root can
change its overlay.

`folders_under(root, limit)`: the folders under the root, breadth-first, sorted by name within
one folder, at most `limit` of them, the root not included. It skips every entry named `.git`,
does not follow symbolic links, and skips a folder it cannot read. It reaches Explorer windows
open on other folders of the working tree, which upstream reaches through TGitCache's crawl. The
limit of 1000 bounds the walk in a large repository. A folder deeper than the limit keeps its
overlays until Explorer asks again.

**macOS** (`core-foundation-sys` 0.8, already in `Cargo.lock`, as a
`cfg(target_os = "macos")` dependency of `koopagit-proc`):

`CFNotificationCenterPostNotification(CFNotificationCenterGetDistributedCenter(),
"dev.koopagit.StatusChanged", <root as a CFString>, NULL, true)`. The root travels as the
notification's `object` string, because a distributed notification's `userInfo` is not
delivered to a sandboxed observer. macOS file names are UTF-8, so the root converts without
loss. `paths` is not used.

**Linux** (`zbus` as `koopagit-dialogs` pins it, `>=5, <5.19`, as a
`cfg(target_os = "linux")` dependency of `koopagit-proc` with the features its blocking
connection needs; Slint already builds `zbus` into the launcher):

On the session bus, a broadcast signal (no destination) with object path `/dev/koopagit/Shell`,
interface `dev.koopagit.Shell`, member `StatusChanged` and body `(ay)`: the root's raw bytes
(`OsStrExt::as_bytes`), with no trailing NUL. A name that is not UTF-8 keeps its bytes. `paths`
is not used. No session bus means nothing is sent.

### Part 3: the Explorer extension (`crates/koopagit-explorer`)

1. `Expiring` (`crates/koopagit-shell/src/expiring.rs`) gains `pub fn clear(&mut self)`, which
   drops the entry, with a unit test.
2. `com.rs` opens the event once, lazily, with `CreateEventW(None, false, false,
   "KoopaGitCacheInvalidationEvent")`, and keeps the handle for the life of the DLL (stored as an
   integer in a `OnceLock`, since a `HANDLE` is not `Sync`). A failure to open it leaves the
   extension working as today.
3. `cached_overlay` first calls `WaitForSingleObject(event, 0)`. When it returns `WAIT_OBJECT_0`,
   it clears `LAST_STATUS` before the lookup. The event is auto-reset, as upstream: one Explorer
   process consumes it. With "Launch folder windows in a separate process", another Explorer
   process can keep one overlay for up to 1 s longer, as upstream does.
4. The crate's `windows` dependency gains the `Win32_System_Threading` feature. The calls run
   inside the existing panic guard, as everything in `IsMemberOf` does.

### Part 4: the Finder Sync extension (`integrations/macos/FinderSync/FinderSync.swift`)

1. **Observed folders.** The extension overrides `beginObservingDirectory(at:)` and
   `endObservingDirectory(at:)`. On `queue`, they add and remove `url.path` in
   `observed: Set<String>`. Finder calls them for the folders it shows.
2. **Listening.** `init()` adds an observer on `DistributedNotificationCenter.default()` for
   the name `dev.koopagit.StatusChanged` (a name, never `nil`, as the sandbox requires). The
   handler reads `notification.object as? String` as the root, ignores a notification without
   one, and hops to `queue`.
3. **Which folders are affected.** A folder `dir` is affected when it equals the root, lies under
   it (`dir` starts with `root + "/"`), or is the root's parent folder (which lists the root
   folder itself). The check is done against the root as sent and against its
   `resolvingSymlinksInPath()` form, so `/tmp` and `/private/tmp` both match.
4. **On `queue`:** every affected entry of `statusCache` is removed. Then for each affected
   folder in `observed`, the extension fetches the folder's status as `directoryStatus` does
   (which stores a fresh entry), and calls `setBadgeIdentifier` for every entry the folder
   listing returned: the listing's id, or `""` for `none` or a missing path, exactly as
   `requestBadgeIdentifier` decides. `fetchStatus` returns the listed paths as well as the
   statuses, so the extension knows every entry of the folder.
5. Finder has no call that makes it ask `requestBadgeIdentifier` again, so setting the badges
   directly is how the extension re-requests them.

The serial `queue` runs a fetch to its end before the handler, so a listing fetched before the
notification is dropped by the handler and never outlives it.

### Part 5: the Nautilus extension (`integrations/nautilus/koopagit_nautilus.py`)

1. **Listening.** `__init__` gets the session bus with `Gio.bus_get_sync(Gio.BusType.SESSION,
   None)` and calls `signal_subscribe(None, "dev.koopagit.Shell", "StatusChanged",
   "/dev/koopagit/Shell", None, Gio.DBusSignalFlags.NONE, self._on_status_changed)`. A
   `GLib.Error` there (no session bus) leaves the extension working as today, without the
   refresh. The callback runs on Nautilus's main thread.
2. **The root.** The handler reads the body's `ay` as bytes
   (`params.get_child_value(0).get_data_as_bytes().get_data()`) and decodes it with
   `os.fsdecode`. An empty root is ignored.
3. **Asked paths.** `update_file_info_full` records each local path it is asked about in
   `self._asked: OrderedDict[directory -> set(path)]`, bounded like the status cache: at most
   `CACHE_SIZE` folders, the least recently asked dropped first.
4. **Which folders are affected.** The same rule as Finder: the root, a folder under it
   (`dir.startswith(root + os.sep)`), or the root's parent folder, checked against the root as
   sent and its `os.path.realpath`.
5. **On the signal:** for each affected folder,
   - its `_StatusCache` entry is dropped (a new `drop(directory)` method);
   - when a fetch for it is pending, the folder is added to `self._stale`;
   - each path recorded in `_asked` for it is looked up with
     `Nautilus.FileInfo.lookup_for_uri(uri)`, with the URI from
     `Gio.File.new_for_path(path).get_uri()`.
     When Nautilus still has the file, the extension calls `invalidate_extension_info()` on it,
     so Nautilus asks for its emblem again. A path Nautilus no longer has is skipped.
6. **A fetch that was in flight.** `_finish_fetch` for a folder in `_stale` removes it from
   `_stale`, does not store the listing in the cache, completes the waiters with the listing as
   today, and then calls `invalidate_extension_info()` on each waiter's file. Nautilus asks
   again, misses the cache, and starts a fresh fetch. A listing taken before the operation
   ended is never cached after the signal.

The module docstring names the signal.

### Part 6: docs

- `docs/divergences.md`, Shell integration table, a new row "Refresh after an operation":
  TortoiseGit sets `TortoiseGitCacheInvalidationEvent`, sends `SHCNE_UPDATEITEM` for the files a
  command acted on, and asks TGitCache to crawl their folders, at process exit. KoopaGit: the
  29 commands of Part 1 notify at exit for their whole working tree. Windows sets
  `KoopaGitCacheInvalidationEvent` and sends `SHCNE_UPDATEITEM` for the command's paths, the
  folders above them and the root, and `SHCNE_UPDATEDIR` for those folders and up to 1000
  folders of the working tree. macOS posts the distributed notification
  `dev.koopagit.StatusChanged`; Finder drops the working tree's listings and sets the badges of
  the folders it shows. Linux emits the D-Bus signal `dev.koopagit.Shell.StatusChanged`;
  Nautilus drops the listings and asks again for the files it showed. Reason: there is no cache
  process to crawl and report changes, and Finder and Nautilus have no shell change
  notification.
- The "Status cache" row's reason, "Without a cache process, nothing else tells the extension
  that a file changed.", gains: "except the launcher's notice when a command ends (see Refresh
  after an operation)."
- `integrations/nautilus/README.md` and `integrations/macos/README.md`: one sentence each on
  the refresh and its signal or notification name.
- `CHANGELOG.md`, under Unreleased, Added: "Explorer, Finder and Nautilus show the new overlays
  when a KoopaGit command that changes the working tree ends."

### Part 7: tests

1. **Rust, `refresh.rs`:**
   - every name in `NOTIFYING` is in `COMMANDS` (no typo can make a command silent). This test
     sits in `main.rs`'s test module, where `COMMANDS` is;
   - `commit`, `revert`, `add`, `remove`, `resolve`, `switch`, `merge`, `pull`, `stashsave`,
     `cleanup` with a working tree give that working tree;
   - `log`, `diff`, `blame`, `settings`, `fetch`, `push`, `about` give `None`, with or without
     a working tree;
   - `repocreate` without a repository gives its first path, a relative first path made
     absolute against `cwd`, and `cwd` when no path is given;
   - `importpatch` without a repository gives `None`;
   - `explorer_items`: the root alone; a file two folders deep gives the file, both folders and
     the root; a path outside the root is skipped; duplicates are removed and the result is
     sorted;
   - `folders_under` with `tempfile`: breadth-first order, `.git` skipped, the limit respected,
     a symbolic link to a folder not followed (Unix only).
2. **Rust, `expiring.rs`:** `clear` empties a filled cache.
3. **Python** (`integrations/nautilus/test_koopagit_nautilus.py`, run by CI's existing
   `unittest` step). The stubs gain `Gio` (`bus_get_sync`, a connection whose
   `signal_subscribe` records the callback, `BusType`, `DBusSignalFlags`, `File.new_for_path`) and
   `Nautilus.FileInfo.lookup_for_uri`. Tests:
   - the extension subscribes with the interface, member and path above, and a `GLib.Error`
     from `bus_get_sync` leaves it working;
   - a signal for a root drops the cache entries of the root, a folder under it and the root's
     parent, and keeps a sibling folder whose name starts with the root's name
     (`/r/repo` versus `/r/repo2`);
   - the asked files of affected folders are invalidated, and a path `lookup_for_uri` does not
     find is skipped;
   - a fetch pending when the signal arrives completes its waiters, does not fill the cache,
     and invalidates the waiters' files;
   - a root whose bytes are not UTF-8 matches the folders with the same bytes;
   - `_asked` never holds more than `CACHE_SIZE` folders.
4. **Swift** has no test harness. CI's macOS job compiles it (`integrations/macos/build.sh`).
   The run-time checks are in the To-dos.

### Out of scope

- Actions taken inside a viewer window that stays open: Reset, Switch, Cherry-pick or Revert
  from Log, Reflog or Browse References. The issue lists Log as read-only. A notice for each
  action, sent while the window stays open, can be its own item.
- New folders made by Clone and New Worktree. The file managers see a new folder on their own.
- A command started with paths in several working trees notifies only the one it opened, as it
  acts only on that one.

## To-dos

- **Check the refresh in Windows Explorer.** Install the build on Windows, open a working tree
  in Explorer, modify a file, and commit it from the context menu. The overlay of the file and
  of its folders turns from Modified to Normal without F5. Also check a second Explorer window
  open on a subfolder of the working tree. Who: the owner, or anyone with Windows. When: before
  the merge. What does not work until then: CI compiles the Windows code but never runs Explorer,
  so a notice Explorer ignores would only show there.
- **Check the refresh in Finder.** Build with `integrations/macos/build.sh`, enable the extension,
  modify a file in a working tree and commit it from the Finder menu. The badge changes without
  leaving the folder. Who: the owner, or anyone with a Mac. When: before the merge. What does not
  work until then: whether the sandboxed extension receives the distributed notification is only
  seen in a running Finder.
- **Check the refresh in Nautilus.** Install with `integrations/nautilus/install.sh`, restart
  Nautilus, modify a file in a working tree and commit it from the menu. The emblem changes
  without a reload. Who: the owner, or anyone with a GNOME desktop. When: before the merge. What
  does not work until then: the unit tests stub Gio and Nautilus, so a wrong call into the real
  API would only show there.

## Decisions

### Decision 1: Which working tree and paths does the launcher report?

- **The whole working tree, plus the command's paths on Windows.** The launcher does not know
  which files a dialog changed (a commit can include files beyond the selection), so the
  extensions refresh everything they show of that working tree.
- **Only the command's paths, as upstream.** Upstream relies on TGitCache to crawl folders and
  find the rest; KoopaGit has no such process, so a commit started on a folder would refresh only
  that folder's own overlay.

**Recommended:** the whole working tree, plus the command's paths on Windows.
**Chosen:** the whole working tree, plus the command's paths on Windows.
**Why:** without a cache process, only the working tree as a whole is a safe unit. Finder and
Nautilus only re-query folders they show, so the cost is bounded by what is on screen.

### Decision 2: Which commands notify?

- **A fixed list of 29 commands whose dialogs can change the working tree or the index.** Viewers,
  ref-only commands and commands that make new folders send nothing.
- **Every command that needs a working tree.** Simpler, but Log, Diff and Blame would make the
  file managers re-query on every close, which the issue rules out.

**Recommended:** the fixed list.
**Chosen:** the fixed list.
**Why:** the issue asks that read-only commands send nothing. A test ties the list to the
launcher's command table, so a renamed command cannot drop out silently.

### Decision 3: When does a notifying command notify?

- **When `dispatch` returns, however the command ended.**
- **Only on success.** Saves a re-query after a cancel, but a failed merge or rebase that left
  conflicts would keep stale badges.

**Recommended:** when `dispatch` returns, however the command ended.
**Chosen:** when `dispatch` returns, however the command ended.
**Why:** it matches upstream, which flushes at process exit, and a failed operation can change
the working tree as much as a successful one.

### Decision 4: How does the Linux launcher reach Nautilus?

- **A D-Bus signal on the session bus.** Broadcast, so every Nautilus process gets it; no files
  to clean up; `zbus` is already built into the launcher through Slint; Python subscribes
  through Gio, which nautilus-python already loads.
- **Unix datagram sockets under `$XDG_RUNTIME_DIR/koopagit/`.** Only the standard library on
  both sides, but each Nautilus process needs its own socket, and the launcher must remove
  sockets that a crashed Nautilus left behind.
- **Run `gdbus emit`.** No Rust dependency, but it quotes the path in GVariant text, which a
  name that is not UTF-8 cannot pass cleanly.

**Recommended:** a D-Bus signal.
**Chosen:** a D-Bus signal.
**Why:** it is the desktop's own mechanism for this, it carries raw path bytes as `ay`, and it
adds no new crate to the build.

### Decision 5: How does Nautilus ask again?

- **Record the paths it was asked about per folder, and call `invalidate_extension_info()` on
  the files Nautilus still has (`lookup_for_uri`).**
- **List the affected folders and look up every entry.** No bookkeeping, but a folder of 20 000
  entries means 20 000 lookups on the main thread.
- **Keep the file objects themselves.** No lookup, but it keeps Nautilus's file objects alive
  after their folders are closed.

**Recommended:** record the asked paths and look them up.
**Chosen:** record the asked paths and look them up.
**Why:** Nautilus only needs to re-ask for files it showed, the record is bounded like the
status cache, and a lookup never creates a file object.

### Decision 6: How does Finder ask again?

- **Track the folders Finder shows (`beginObservingDirectory` and `endObservingDirectory`),
  fetch their status again, and set every badge.**
- **Drop the cache only.** Finder never calls `requestBadgeIdentifier` again on its own, so the
  old badges would stay.

**Recommended:** track the shown folders and set their badges.
**Chosen:** track the shown folders and set their badges.
**Why:** Finder Sync has no call that makes Finder ask again, so setting the badges is the only
way to change what is shown.

### Decision 7: How does Explorer reach open windows of other folders?

- **`SHCNE_UPDATEDIR` for the root, the folders above the command's paths, and up to 1000
  folders of the working tree, breadth-first.**
- **Only the command's paths and the folders above them.** Cheaper, but an Explorer window open
  on a sibling folder keeps its old overlays after a commit started on the root.
- **Ask Explorer for its open windows (`IShellWindows`) and notify only those.** Precise, but a
  COM client in the launcher is a larger change.

**Recommended:** the bounded breadth-first walk.
**Chosen:** the bounded breadth-first walk.
**Why:** it covers the common case of windows near the root with a short walk, and a notice for
a folder no window shows costs Explorer nothing.

### Decision 8: How does the Explorer extension drop its cached overlay?

- **A named auto-reset event, `KoopaGitCacheInvalidationEvent`, as upstream's
  `TortoiseGitCacheInvalidationEvent`.**
- **Rely on the 1 s expiry.** No change in the extension, but a path asked about during the
  operation keeps its old overlay when Explorer asks again within that second.

**Recommended:** the named event.
**Chosen:** the named event.
**Why:** it is upstream's mechanism, it costs one wait call with no timeout per lookup, and the
issue asks that the extensions drop their cached status when notified.
