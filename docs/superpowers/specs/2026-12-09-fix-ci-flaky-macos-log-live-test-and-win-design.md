# Fix CI: flaky macOS log_live test and windows-rs 0.101 build break

Issue: #11

## Goal

CI passes on every job (fmt, msrv, clippy + test on ubuntu, macos and windows) on `main` and
with `windows` / `windows-core` at 0.101. Two separate faults keep it red today. This spec fixes
both. GitHub's macOS runner capacity problem (run 48171457654, "job was not acquired") is not a
code fault and stays out of scope.

## Part 1: the flaky `log_live` test

### Root cause

The test `log_selection_loads_in_the_background` in
`crates/koopagit-dialogs/tests/log_live.rs` waits with a helper, `spin_until`. The helper starts
a repeated 5 ms timer and runs the event loop. Each time the timer fires and the condition holds
(or 10 s have passed), it calls `slint::quit_event_loop()`.

The testing backend (`i-slint-backend-testing` 1.18.1, `testing_backend.rs`, `run_event_loop`)
keeps one queue for quit requests and `invoke_from_event_loop` work. Each turn of its loop takes
one entry from the queue, then fires due timers. So when work from the Log's background worker
is queued ahead of the quit request, and running it takes longer than 5 ms, the timer fires again
before the quit request is reached. It queues a second quit request. The loop ends at the first
one, and the second one stays in the queue.

The next `run_event_loop` call (the next `spin_until` or `settle`) takes that leftover quit
request first and returns at once. This matches the failing run: the binary finished in 0.51 s,
so the 10 s timeout never ran out, and the second `spin_until` (line 88) returned while its
condition was still false. A slow macOS runner makes the second timer firing more likely. That
is why ubuntu and windows pass.

The Log dialog's own code is not at fault. `LatestWorker` (`crates/koopagit-dialogs/src/worker.rs`)
checks the request's generation on the worker thread and again on the UI thread before it applies
a result, so a stale result never lands. Nothing in the dialog calls `quit_event_loop`.

`crates/koopagit-dialogs/tests/compare_live.rs` has a copy of the same helper and the same fault.

### Fix

1. Move `spin_until` and the timed `settle(ms)` into `crates/koopagit-dialogs/tests/common/mod.rs`
   as shared helpers. The shared timed helper is named `settle_for(ms)`, because `diffpane.rs`
   already has its own `settle()` (mocked time, no event loop) and keeps it. `log_live.rs` and
   `compare_live.rs` use the shared helpers and drop their own copies; `log_live.rs` calls
   `settle_for` where it called `settle`.
2. `spin_until` asks the event loop to quit exactly once per call. A `Cell<bool>` set on the
   first quit request makes later timer firings do nothing.
3. `spin_until` fails loudly when the event loop ends early. When `run_event_loop` returns, the
   condition is false and less than the 10 s timeout has passed, the helper panics with the
   message "the event loop quit before the condition held or the timeout ran out". A future
   stray quit request then names itself instead of showing up as a failed assertion.
4. The test's checks stay as they are: only the last selection's result lands, the diff shows
   `a1` for `a.txt`, and after `settle(150)` the file list is still `["a.txt"]`. No timeout is
   raised and no check is removed.

### How the build checks it

- `cargo test -p koopagit-dialogs --test log_live --test compare_live` passes.
- The build runs `log_live` 30 times in a row on this Mac, and every run passes.
- A short test of the helper itself is not added. The testing backend allows one event loop per
  test binary, and a new binary only for the helper costs more than it shows.

## Part 2: `windows` and `windows-core` 0.101

### The fault

`windows-core` 0.101's `#[implement]` macro requires the COM object type to be `Sync`.
`ContextMenuHandler` in `crates/koopagit-explorer/src/lib.rs` holds its state in a
`RefCell<MenuState>`, which is not `Sync`. The build fails with `E0277` (5 errors, reported at the
three `#[implement]` lines).

### Fix

1. In `crates/koopagit-explorer/Cargo.toml`, set `windows-core = "0.101"` and
   `windows = { version = "0.101", ... }` with the same feature list. Update `Cargo.lock` for these
   two crates and the `windows-*` crates they pull in, and nothing else: the other updates in
   Dependabot's PR #10 (`rfd`, `zbus` and the rest) stay out of this item.
2. `ContextMenuHandler.state` becomes `Mutex<MenuState>` (`std::sync::Mutex`, already imported in
   the file). Every `borrow()` / `borrow_mut()` becomes a lock. A poisoned lock is recovered with
   `PoisonError::into_inner`, so one earlier panic does not cause a second panic inside Explorer.
   The `use std::cell::RefCell;` line goes.
3. Any other error that 0.101 brings (a moved or renamed type, a changed method signature) is
   fixed in the same file, keeping the behaviour the same. `OverlayHandler` and `Factory` hold only
   `Copy` data and need no change unless the compiler says so.

### How the build checks it

The `x86_64-pc-windows-msvc` target is installed on this Mac, and the crate type-checks for it
today. The build runs:

- `cargo check -p koopagit-explorer --target x86_64-pc-windows-msvc --locked`
- `cargo clippy -p koopagit-explorer --target x86_64-pc-windows-msvc --all-targets --locked -- -D warnings`

Both pass. CI's windows job is the final check after the push.

## Out of scope

- GitHub's macOS runner capacity (cancelled jobs with no steps).
- The other dependency updates in PR #10. Dependabot rebases that pull request after this item
  merges, and it then carries only the remaining updates.
- Changes to `.github/workflows/`. None are needed.

## To-dos

None.

## Decisions

### Decision 1: Where is the flaky test fixed?

- **In the test helper.** The helper sends only one quit request per wait, and fails loudly when
  the event loop ends early.
- **In the Log dialog's background loading.** Change how results are applied.
- **Raise the timeouts or add retries.** Hide the symptom.

**Recommended:** in the test helper.
**Chosen:** in the test helper.
**Why:** the testing backend's queue explains the early return exactly, and the Log's worker
already drops stale results on both threads. Raising timeouts would not help, because the timeout
never ran out.

### Decision 2: Do the copies of `spin_until` become one shared helper?

- **One helper in `tests/common/mod.rs`.** `log_live.rs` and `compare_live.rs` both use it.
- **Fix each copy in place.**

**Recommended:** one helper in `tests/common/mod.rs`.
**Chosen:** one helper in `tests/common/mod.rs`.
**Why:** both copies have the same fault, and `common` already holds the shared test helpers. One
copy cannot drift from the other.

### Decision 3: What replaces `RefCell<MenuState>` in the context-menu handler?

- **`std::sync::Mutex`.** Already used in the file for the overlay cache.
- **`std::sync::RwLock`.** Allows parallel reads.

**Recommended:** `std::sync::Mutex`.
**Chosen:** `std::sync::Mutex`.
**Why:** Explorer calls a handler from one thread at a time, so parallel reads gain nothing, and
the file already uses `Mutex` for the same kind of state.

### Decision 4: Does this item take all of Dependabot's PR #10?

- **Only `windows` and `windows-core`.**
- **All nine updates.**

**Recommended:** only `windows` and `windows-core`.
**Chosen:** only `windows` and `windows-core`.
**Why:** the issue asks for these two. The others (`rfd` 0.18, a wider `zbus` range) change
behaviour on Linux and deserve their own review; `zbus` is capped on purpose, as the comment in
`crates/koopagit-dialogs/Cargo.toml` says.
