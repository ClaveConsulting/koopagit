# Nautilus and Finder Sync extensions: fix status cache expiry and growth, add timeouts, pass paths via stdin, clear stale badges

Issue: #37

## Goal

The Nautilus script and the Finder Sync extension stay cheap and bounded however long the file
manager runs. A slow or hung helper never blocks the file manager's main thread for more than a
few seconds. A folder with 10–20k entries still gets emblems, badges and a context menu.

Today (line numbers from `main` at cd7a2e6):

- `integrations/nautilus/koopagit_nautilus.py`
  - `_dir_status` (:81-98) takes `now` before `_run` and stores it as the entry's time. A helper
    slower than `STATUS_TTL` (2 s) finds its own entry already expired, so it runs again for
    the next file of the same folder. A failure stores `{}` for the same 2 s.
  - `update_file_info` (:100-107) runs the helper on Nautilus's main thread.
  - `_status_cache` (:77) never drops an entry.
  - `status` (:93) and `menu` (:154) get every path on the command line, which fails for a
    large folder (`E2BIG`).
- `integrations/macos/FinderSync/FinderSync.swift`
  - `runHelper` (:99-119) waits with `readDataToEndOfFile` and `waitUntilExit` and no deadline.
    A hung helper blocks the serial status queue, and `menu(for:)` (:153-175) blocks Finder's
    main thread.
  - `statusCache` (:55) never drops an entry.
  - `requestBadgeIdentifier` (:124-132) sets a badge only when the status is not `none`. A file
    whose status becomes `none` (for example, its folder is no longer a work tree), or whose
    helper call failed, keeps its old badge.
  - `status` (:141) and `menu` (:162) get every path on the command line.
  - `String(data:encoding: .utf8)` (:118) drops the whole output when one record is not UTF-8.

`koopagit-shell status --stdin` exists since #30. `koopagit-shell menu` has no stdin mode.

## Design

### Part 1: `koopagit-shell menu --stdin`

1. `koopagit-shell menu [--extended] [--background <dir>] --stdin` reads the selected paths from
   standard input. The separator rule is the one `status --stdin` uses: NUL when the input
   holds a NUL byte, else newlines with a `\r` before a newline dropped. Empty entries are
   skipped. The function `split_path_list` in `crates/koopagit-shell/src/bin/koopagit-shell.rs`
   is reused as it is.
2. With `--stdin`, path arguments (positional, or after `--`) are ignored, as `status --stdin`
   ignores them. `--extended` and `--background <dir>` keep working in any order before or
   after `--stdin`.
3. Without `--stdin`, `menu` never reads standard input, as today.
4. The output for the same selection is byte-for-byte the output of `menu -- <paths...>`.
5. The usage text and the module doc comment gain the line
   `koopagit-shell menu [--extended] [--background <dir>] --stdin`. The sentence about
   separators changes to: "With --stdin, `status` and `menu` read their paths from standard
   input, separated by NUL when the input contains one, else by newlines."
6. A read error on standard input prints `koopagit-shell: cannot read standard input: <error>`
   to stderr and fails, as `status --stdin` does.

### Part 2: the Nautilus script (`integrations/nautilus/koopagit_nautilus.py`)

**Constants** (replacing `TIMEOUT` and `STATUS_TTL`):

| Name | Value | Meaning |
|---|---|---|
| `MENU_TIMEOUT` | 5 s | Deadline for `menu`, which still runs on the main thread. |
| `STATUS_TIMEOUT` | 10 s | Deadline for `status`, which runs in the background. |
| `STATUS_TTL` | 2 s | How long a successful status listing is reused, counted from when the helper returned. |
| `FAILURE_TTL` | 30 s | How long a failed or timed-out listing is reused. |
| `CACHE_SIZE` | 256 | Most folders kept in the status cache. |

**Running the helper.** `_run(args, data=None, timeout)` always works in bytes. It passes `data`
on standard input, or `subprocess.DEVNULL` when `data` is `None`, so the helper never inherits
Nautilus's standard input. It returns `None` on `OSError`, a timeout (where `subprocess.run`
kills the helper) or a non-zero exit, and the output bytes otherwise.

**Path lists on stdin.** A helper-ready list is `b"".join(os.fsencode(p) + b"\0" for p in paths)`.
`status` runs as `status --stdin`, and the file menu runs as `menu --stdin` (with `--extended`
never sent, as today). The background menu keeps `menu --background <dir>` with no stdin. The
menu output is parsed with `json.loads` on the bytes.

**The status cache.** A small class `_StatusCache` with an injectable clock (default
`time.monotonic`) holds `directory -> (expires, {path: overlay id})` in an
`collections.OrderedDict`.

- `get(directory)` returns the listing when the entry has not expired, and moves the entry to
  the most-recently-used end. An expired entry counts as a miss.
- `put(directory, ok, listing)` stamps the entry when it is called, which is when the helper
  returned: `expires = now + (STATUS_TTL if ok else FAILURE_TTL)`. A failure stores an empty
  listing. Then it drops every expired entry, and then drops least-recently-used entries until
  at most `CACHE_SIZE` remain.

**Fetching a listing.** `_fetch_status(directory) -> (ok, listing)` lists the folder (skipping
`.git`), runs `status --stdin` with `STATUS_TIMEOUT`, and parses the NUL-terminated
`<id>\t<path>` records as today. An empty folder is `(True, {})` without running the helper. A
folder that cannot be listed is `(False, {})`. A helper that returns `None` is `(False, {})`.

**Emblems in the background.** The extension implements
`update_file_info_full(provider, handle, closure, file)` and `cancel_update(provider, handle)`
in place of `update_file_info`.

1. A file that is not local, or whose path has a `.git` component, returns
   `Nautilus.OperationResult.COMPLETE` with no emblem.
2. When `_StatusCache.get(dir)` hits, the emblem is added on the spot and the call returns
   `COMPLETE`.
3. Otherwise the call adds a waiter `(handle, closure, file, path)` to `self._pending[dir]` and
   returns `Nautilus.OperationResult.IN_PROGRESS`. When `dir` had no pending list before, it
   submits `_fetch_status(dir)` to a `concurrent.futures.ThreadPoolExecutor(max_workers=2)`.
   This gives one request in flight per folder, and at most two helpers at a time.
4. The worker thread only lists the folder, runs the helper and parses. It never touches a
   Nautilus or GObject object. When done, it hands `(dir, ok, listing)` to the main thread with
   `GLib.idle_add`.
5. On the main thread, the handler calls `_StatusCache.put`, pops `self._pending[dir]`, and for
   each waiter adds its emblem (when the listing has one) and calls
   `Nautilus.info_provider_update_complete_invoke(closure, provider, handle,
   Nautilus.OperationResult.COMPLETE)`. A failure also completes with `COMPLETE` and no emblem.
   The handler returns `False`, so it runs once.
6. `cancel_update` removes the waiter with that handle from every pending list. A cancelled
   waiter is never completed. A pending list that becomes empty stays, so the running request is
   not submitted twice. Its result still fills the cache.
7. A worker exception is caught in the worker and delivered as `(dir, False, {})`, so no waiter
   is left pending.

**The context menu** stays synchronous, because Nautilus's menu providers return their items
directly. It is bounded by `MENU_TIMEOUT`, as today with `TIMEOUT`.

The module docstring is updated to name `status --stdin` and `menu --stdin`.

### Part 3: the Finder Sync extension (`integrations/macos/FinderSync/FinderSync.swift`)

**Constants**: the same five as Nautilus, as `private let` values at file scope, with the same
values and meanings.

**Running the helper.** `runHelper(_ args: [String], input: Data? = nil, timeout: TimeInterval) -> Data?`:

1. Standard input is a `Pipe` when `input` is given, else `FileHandle.nullDevice`. Standard
   error stays `FileHandle.nullDevice`.
2. After `process.run()`, a global-queue task writes `input` with
   `try handle.write(contentsOf:)` and closes the write end, and a second task reads standard
   output to the end. Writing and reading on separate tasks means a helper that fills its
   output pipe before it has read all its input cannot deadlock.
3. A `DispatchGroup` covers the reader task and the process's `terminationHandler`. The caller
   waits on it with `timeout`.
4. On timeout, the extension calls `process.terminate()` (SIGTERM). When the process has not
   exited one second later, it sends `kill(process.processIdentifier, SIGKILL)`. The call
   returns `nil`.
5. A non-zero exit status returns `nil`. Otherwise it returns the output bytes.
6. `init()` calls `signal(SIGPIPE, SIG_IGN)`, so a helper that exits before reading its input
   makes the write fail with an error instead of killing the extension. The write error is
   ignored, and the exit status decides the result.

**Path lists on stdin.** A path list is each path's UTF-8 bytes (`url.path` or the joined
directory entry, the same strings the listing keys use) followed by one NUL byte. `status` runs
as `status --stdin`. The item menu runs as `menu [--extended] --stdin`. The container menu
keeps `menu [--extended] --background <dir>` with no input.

**Parsing.** The `status` output is split on NUL bytes as `Data`. Each record is decoded as
UTF-8 on its own, and a record that does not decode is skipped. One bad record no longer drops
the whole listing. The menu output is passed to `JSONSerialization` as `Data`.

**The status cache.** Entries are `struct CacheEntry { expires: Date; lastUsed: UInt64; statuses: [String: String] }`,
read and written only on the serial `queue`, as today.

- A hit is an entry whose `expires` is in the future. A hit sets `lastUsed` from a counter that
  grows by one per lookup.
- An entry is stored after the helper returns: `expires = now + (ok ? STATUS_TTL : FAILURE_TTL)`.
  Then expired entries are dropped, and then the entries with the lowest `lastUsed` are dropped
  until at most `CACHE_SIZE` remain.
- `directoryStatus` returns `(ok, statuses)`. A folder that cannot be listed, or a helper that
  returns `nil`, is a failure with no statuses.

**Clearing badges.** `requestBadgeIdentifier` sets the badge when the listing has an id other
than `none` for the path. In every other case (status `none`, path not in the listing, or a
failed call) it calls `setBadgeIdentifier("", for: url)`, which clears an old badge.

**The context menu** still runs on the main thread in `menu(for:)`, bounded by `MENU_TIMEOUT`.

### Part 4: tests

1. **Rust** (`crates/koopagit-shell/tests/status_cli.rs`): `menu --stdin` with the fixture's
   paths, NUL-separated and newline-separated, prints the same output as `menu -- <paths...>`.
   `menu --stdin` with `--extended` before and after `--stdin` matches `menu --extended --`.
   `--help` mentions `menu` together with `--stdin`.
2. **Python** (`integrations/nautilus/test_koopagit_nautilus.py`, standard-library `unittest`).
   Before it imports the script, the test puts stub `gi` and `gi.repository` modules in
   `sys.modules`. The stubs provide `GObject.GObject`, `GLib.idle_add`, the
   `Nautilus.MenuProvider` and `Nautilus.InfoProvider` base classes, `Nautilus.OperationResult`
   and `Nautilus.info_provider_update_complete_invoke`. The tests use a fake clock and stub
   `_run` and the executor, and check:
   - an entry is stamped when `put` is called: a fetch that takes longer than `STATUS_TTL` on
     the fake clock is still a hit right after it is stored;
   - a success expires after `STATUS_TTL` and a failure after `FAILURE_TTL`;
   - the cache never holds more than `CACHE_SIZE` entries, drops expired entries on `put`, and
     evicts the least recently used entry first;
   - two files of one folder, requested before the fetch finishes, run the helper once, both
     return `IN_PROGRESS`, and both are completed with their emblems;
   - a cancelled waiter is not completed, and the other waiter of the same folder is;
   - a failed or timed-out helper completes every waiter with no emblem;
   - the helper gets `["status", "--stdin"]` with NUL-terminated `os.fsencode` paths, including
     a name with a newline and a name that is not UTF-8;
   - the file menu runs `["menu", "--stdin"]` with the selected paths on standard input.
   Run with `python3 -m unittest discover -s integrations/nautilus`. The build session runs it
   next to the workspace checks. It is not added to CI (Decision 6).
3. **Swift** has no test harness. The person who checks the build on a Mac follows the manual
   steps in the pull request (To-dos).

The pull request describes the manual checks:

- Nautilus: install with `integrations/nautilus/install.sh`, restart Nautilus, open a work tree
  and a folder with 15 000 files (`seq 15000 | xargs -I{} touch f{}` inside a work tree). Both
  get emblems, Nautilus stays responsive while they load, and right-click on a selection of all
  15 000 files shows the menu. With `KOOPAGIT_SHELL` pointing to a script that sleeps 60 s,
  Nautilus stays usable and shows no emblems.
- Finder: build with `integrations/macos/build.sh`, enable the extension, and repeat the same
  checks. Then modify a file (the Modified badge shows), revert it, and check the badge changes;
  delete `.git` from a test work tree and check the badges go away.

### Part 5: docs

- `integrations/nautilus/README.md`: a "Tests" section with the `python3 -m unittest` command.
- `CHANGELOG.md`, under Unreleased:
  - Added: `koopagit-shell menu --stdin`.
  - Fixed: Nautilus loads emblems in the background and both extensions keep a bounded status
    cache; a hung helper is stopped after a deadline; folders and selections of any size get
    emblems, badges and menus; Finder clears a badge whose file no longer has one.
- `docs/divergences.md`: no change. Nothing here departs from TortoiseGit.

### Out of scope

- Clicking a menu item still passes the item's `invoke` array on the command line
  (`koopagit-shell invoke ...`), and the menu JSON still holds every selected path in each item.
  A selection of thousands of files gets a menu, but a click on it can still fail with `E2BIG`
  (Decision 7).
- The Windows Explorer extension, which runs in process and calls no helper.

## To-dos

- **Build and check the Finder extension on a Mac.** Run `integrations/macos/build.sh`, enable
  the extension, and follow the Finder steps in the pull request. Who: the owner, or anyone with
  a Mac and the Xcode command-line tools. When: before the merge. What does not work until then:
  nothing on Linux, but the Swift change is never compiled by the build session or by CI, so a
  compile error would break the macOS build after the merge.
- **Check the Nautilus extension in a real Nautilus.** Install with
  `integrations/nautilus/install.sh` on a desktop with nautilus-python 4.x and follow the
  Nautilus steps in the pull request. Who: the owner. When: before the merge. What does not
  work until then: the unit tests stub Nautilus, so a wrong call into the real
  `update_file_info_full` API would only show there, as missing emblems.

## Decisions

### Decision 1: How does Nautilus run the status helper off its main thread?

- **`IN_PROGRESS` with `update_complete_invoke`.** `update_file_info_full` returns
  `IN_PROGRESS`, a worker runs the helper, and the main thread completes each waiting file with
  its emblem.
- **Return at once, then invalidate.** `update_file_info` returns with no emblem, and after the
  worker finishes the script calls `file.invalidate_extension_info()`, so Nautilus asks again
  and hits the cache.

**Recommended:** `IN_PROGRESS` with `update_complete_invoke`.
**Chosen:** `IN_PROGRESS` with `update_complete_invoke`.
**Why:** it is the API nautilus-python provides for this, the issue names it, and it does not
make Nautilus ask about every file twice.

### Decision 2: How long are listings kept?

- **2 s for a success and 30 s for a failure, from when the helper returned.**
- **One TTL for both.** Simpler, but a missing or hung helper runs again every 2 s.

**Recommended:** 2 s for a success and 30 s for a failure.
**Chosen:** 2 s for a success and 30 s for a failure.
**Why:** 2 s is today's value. A failure is usually a missing helper or a status slower than
the deadline, and running it again soon gives the same result at the same cost.

### Decision 3: How is the cache bounded?

- **Drop expired entries on insert, then cap at 256 by least recently used.**
- **Drop expired entries only.** Bounded by time, but a search view across thousands of folders
  can still fill it within 30 s.
- **Cap only.** Expired entries stay in memory until the cap is reached.

**Recommended:** drop expired entries on insert, then cap at 256 by least recently used.
**Chosen:** drop expired entries on insert, then cap at 256 by least recently used.
**Why:** both together cost a few lines, and an entry can hold a listing of 20k paths, so a hard
cap matters.

### Decision 4: How does the menu get the selected paths on stdin?

- **A `menu --stdin` flag in `koopagit-shell`, with the `status --stdin` separator rule.**
- **Keep the menu's paths on the command line.** No Rust change, but a large selection gets no
  menu, which the issue asks to fix.

**Recommended:** a `menu --stdin` flag.
**Chosen:** a `menu --stdin` flag.
**Why:** `status --stdin` exists only for `status`. The same flag and rule keep both commands
alike and reuse the existing parser.

### Decision 5: What deadlines do the helper calls get?

- **5 s for the menu, 10 s for status, on both platforms.** Finder stops a hung helper with
  SIGTERM, then SIGKILL one second later.
- **5 s for both.** Today's Nautilus value, but status now runs in the background, and a large
  repository can need longer.

**Recommended:** 5 s for the menu and 10 s for status.
**Chosen:** 5 s for the menu and 10 s for status.
**Why:** the menu blocks the file manager's main thread, so it keeps today's 5 s. Status runs in
the background, so a longer deadline costs only a later emblem. On Finder the status queue is
serial, so the deadline still caps how long one folder can hold up the others.

### Decision 6: Where do the Python tests run?

- **A standard-library `unittest` file beside the script, run by hand and by the build session.**
- **Also in CI.** Catches regressions on every pull request, but it changes
  `.github/workflows/ci.yml`, which autopilot cannot push.

**Recommended:** a `unittest` file beside the script, not in CI.
**Chosen:** a `unittest` file beside the script, not in CI.
**Why:** the issue asks for what is practical. Adding a CI step can be its own small item that
a person pushes.

### Decision 7: Does a click on a large selection move to stdin too?

- **No, keep `invoke` on the command line.** The menu shows for any selection. A click on a very
  large one can still fail.
- **Yes, add `invoke --stdin` and change the menu JSON.** The menu JSON repeats every path in
  each item, so this needs a new way to refer to the selection, which is a larger change.

**Recommended:** no, keep `invoke` on the command line.
**Chosen:** no, keep `invoke` on the command line.
**Why:** the issue asks for badges and a menu. Opening a dialog on thousands of selected files
is rare, and changing the menu format touches all three extensions.
