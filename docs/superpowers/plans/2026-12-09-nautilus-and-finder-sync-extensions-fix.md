# Plan: bounded, non-blocking Nautilus and Finder Sync extensions

**Goal**: Both file-manager extensions keep a bounded status cache stamped when the helper
returns, stop a hung helper after a deadline, send paths on standard input, and (Finder) clear
stale badges; Nautilus loads emblems off its main thread.

**Spec**: docs/superpowers/specs/2026-12-09-nautilus-and-finder-sync-extensions-fix--design.md

**Drift**: none that changes the design. The tree matches the spec's line references at
cd7a2e6. This machine has no Swift compiler for macOS. Task 3 type-checks and exercises the
helper-running, parsing and cache code on Linux in a `swift:6.0-noble` container (Cocoa and
FinderSync are not available there), so the full build on a Mac stays a to-do. Two small
details differ from Part 3's wording: the cache lookup (`directoryStatus`, returning the
listing) and the fetch (`fetchStatus`, returning `(ok, statuses)`) are two functions, as in
the Nautilus script; and the reader task writes into a small `OutputBuffer` class, so the
Swift 6 compiler gives no warning about a captured variable. The Nautilus waiter also keeps
the `provider` it was called with, for `update_complete_invoke`.

**Global constraints**

- Constants on both platforms: `MENU_TIMEOUT` 5 s, `STATUS_TIMEOUT` 10 s, `STATUS_TTL` 2 s,
  `FAILURE_TTL` 30 s, `CACHE_SIZE` 256.
- A cache entry is stamped when the helper returned; expired entries are dropped on insert,
  then least-recently-used entries until at most `CACHE_SIZE` remain.
- Path lists on stdin are each path's bytes followed by one NUL byte.
- `menu --stdin` uses the `status --stdin` separator rule via the existing `split_path_list`.
- Usage and module doc line: `koopagit-shell menu [--extended] [--background <dir>] --stdin`.
  Separator sentence: "With --stdin, `status` and `menu` read their paths from standard input,
  separated by NUL when the input contains one, else by newlines."
- Read error text: `koopagit-shell: cannot read standard input: <error>`.
- `invoke` stays on the command line (Decision 7). No CI change (Decision 6). No change to
  `docs/divergences.md`.

**File list**

- `crates/koopagit-shell/src/bin/koopagit-shell.rs`: the `menu --stdin` flag, usage, doc.
- `crates/koopagit-shell/tests/status_cli.rs`: CLI tests for `menu --stdin`.
- `integrations/nautilus/koopagit_nautilus.py`: constants, `_run` in bytes with stdin,
  `_StatusCache`, `_fetch_status`, background `update_file_info_full` / `cancel_update`,
  menu via `menu --stdin`.
- `integrations/nautilus/test_koopagit_nautilus.py`: unittest with stub `gi` modules.
- `integrations/nautilus/README.md`: a "Tests" section.
- `integrations/macos/FinderSync/FinderSync.swift`: deadline `runHelper`, bounded cache,
  badge clearing, stdin path lists, per-record UTF-8 parsing.
- `CHANGELOG.md`: Added and Fixed entries under Unreleased.

## Tasks

### Task 1: the `menu --stdin` flag

Deliverable: `koopagit-shell menu [--extended] [--background <dir>] --stdin` reads the
selection from standard input and prints the same JSON as `menu -- <paths...>`.
Spec: Part 1 (items 1 to 6), Part 4 item 1, Part 5 (CHANGELOG Added).
Files: `koopagit-shell.rs`, `status_cli.rs`, `CHANGELOG.md`.
Produces: the `menu --stdin` command line that tasks 2 and 3 call. With `--stdin`, positional
and `--` paths are ignored; without it, stdin is never read.

### Task 2: the Nautilus extension

Deliverable: the Nautilus script loads emblems in the background with one request per folder,
keeps a bounded cache stamped on return, sends `status --stdin` and `menu --stdin` path lists,
and has a stdlib unittest.
Spec: Part 2 (all), Part 4 item 2, Part 5 (README Tests, CHANGELOG Fixed for Nautilus).
Files: `koopagit_nautilus.py`, `test_koopagit_nautilus.py`, `README.md`, `CHANGELOG.md`.
Produces: `_run(args, data=None, timeout=...) -> bytes | None`; `_StatusCache(clock)` with
`get(directory) -> dict | None` and `put(directory, ok, listing)`; `_fetch_status(directory) ->
(ok, listing)`; extension methods `update_file_info_full(provider, handle, closure, file)`,
`cancel_update(provider, handle)` and a main-thread completion handler.

### Task 3: the Finder Sync extension

Deliverable: `FinderSync.swift` stops a hung helper after its deadline, sends paths on stdin,
keeps a bounded LRU cache stamped on return, parses records one by one, and clears badges for
`none` or failed paths.
Spec: Part 3 (all), Part 5 (CHANGELOG Fixed for Finder).
Files: `FinderSync.swift`, `CHANGELOG.md`.
Produces: `runHelper(_:input:timeout:) -> Data?`, `CacheEntry`, `directoryStatus(_:) -> (Bool,
[String: String])`. No automated test (Part 4 item 3); not compiled on this machine.

## Spec coverage

Part 1 is task 1. Part 2 is task 2. Part 3 is task 3. Part 4 items 1 and 2 are in tasks 1 and 2;
item 3 is the manual check in the pull request. Part 5 is split across tasks 1 to 3. The two
to-dos (Mac build check, real Nautilus check) go in the outcome.
