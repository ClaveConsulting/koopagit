# Long-lived windows: release closed child windows and reap spawned child processes

Issue: #28

## Goal

A Log, Commit or Working Tree window that stays open all day does not grow with every action
taken from it. Three leaks are fixed:

1. A non-modal child window registered with `nonmodal::keep_alive` is released after it closes
   or hides, together with its models, captured closures and output text.
2. The `ON_DONE` callback of a progress job runs even when its progress window was closed before
   the job finished, so the callback no longer stays in the map forever.
3. Child processes that are spawned and not waited on are waited on by a small reaper thread, so
   exited children do not stay zombies on Unix until the parent process ends.

Nothing a person sees changes. TortoiseGit has no such leaks to match, so there is no divergence
to record in `docs/divergences.md`.

## Background

Line numbers are from commit `470bc3f`.

- `crates/koopagit-dialogs/src/nonmodal.rs` pushes every handle into a thread-local
  `Vec<Box<dyn Any>>` and never removes it.
- Slint 1.18 already keeps a shown window alive: `WindowInner` holds a strong reference to the
  component while it is shown (`strong_component_ref` in `i-slint-core` `window.rs`), drops it in
  `hide()`, and `Window::is_visible()` reads exactly that reference. So the registry is only
  needed for the step from "hidden" to "dropped".
- `progress::start` (`progress.rs` around line 179) stores the `on_done` callback in the
  thread-local `ON_DONE` map. The worker thread removes and calls it only inside
  `weak.upgrade_in_event_loop(...)`. When the progress window was hidden and dropped before the
  job ended, the upgrade fails, the closure never runs, and the entry stays. `worktree.rs` (the
  Remove worktree and Prune worktrees jobs, around lines 477 and 495) drops the handle returned
  by `progress::start`, so closing that progress window early loses the list reload.
- These spawns are never waited on: `lib.rs` `spawn_launcher`, `diffcmd.rs` `spawn`,
  `applypatch.rs` (the `merge` closure), `logactions.rs` (the `koopagit-merge /diff:` launch),
  `filelist_actions.rs` (open, reveal in file manager, open with: about lines 1261–1319),
  `osopen.rs` (`open`, `explore_to`), `misc.rs` (URL opener), `editor.rs` (external editor),
  `sendmail.rs` (URL opener), and `koopagit-core/src/hooks.rs` (a hook with `wait` off).
  The other spawns in the workspace (`log.rs`, `sync.rs`, `worktree.rs`, `clipboard.rs`,
  `progress.rs`) already wait.

## Design

### 1. `keep_alive` releases a window after it is hidden

- `keep_alive` gets a `ComponentHandle` bound: `pub fn keep_alive<C: ComponentHandle + 'static>(handle: C)`.
  Every caller already passes a Slint component (`ProgressDialog`, `MessageBox`, `InputDialog`,
  `ResetDialog`, `StatisticsDialog`, `NotesDialog`, and the others), so no call site changes.
- Each registry entry holds the handle and a way to ask whether its window is visible
  (`handle.window().is_visible()`).
- A sweep drops every entry whose window is not visible. Only a timer runs the sweep: one
  thread-local repeated `slint::Timer` with a 500 ms interval (the interval the window memory
  timer in `window.rs` uses). `keep_alive` starts the timer when the registry was empty. The sweep
  stops the timer when the registry becomes empty.
- `keep_alive` itself never sweeps. It is often called from inside a callback of another kept
  window that has just hidden itself (for example Reset hides and then opens a progress window).
  Dropping that window inside its own callback is unsafe, so a drop only ever happens from the
  timer, on a later turn of the event loop.
- A window whose `show()` failed is not visible, so the next sweep drops it. This is correct:
  nothing can show it again.
- A window hidden and shown again before the next sweep stays registered.
- Window memory is not affected. Its timer holds only a weak reference. When the component is
  gone, it saves the geometry from the samples it already took, as it does today.
- The module's doc comment says the window is kept until it is hidden, not until the process
  ends.

### 2. A progress job's `on_done` runs even when its window is gone

- When the worker thread finishes, it queues the callback with `slint::invoke_from_event_loop`,
  separately from the window update. The queued closure carries only the job id and `ok`. It
  removes the callback from `ON_DONE` and calls it.
- The window update (`upgrade_in_event_loop`, output, status, post-command buttons) is queued
  right after it and stays as it is, minus the callback call. So the order is the same as today:
  callback first, then the window update.
- When the event loop has already ended, `invoke_from_event_loop` fails. The process is ending,
  and the thread-local map goes with it, so the error is ignored.
- `progress::run` (the blocking form, no callback id) is unchanged.

### 3. A reaper for spawned processes

- New module `koopagit_core::process` with two functions:
  - `pub fn reap(child: std::process::Child) -> std::thread::JoinHandle<std::io::Result<std::process::ExitStatus>>`
    starts a thread named `koopagit-reaper` with a 64 KiB stack that calls `child.wait()` and
    returns its result.
  - `pub fn spawn_detached(cmd: &mut std::process::Command) -> std::io::Result<()>` spawns `cmd`
    on the calling thread and hands the child to `reap`. A spawn error is returned at once, so
    every caller reports errors exactly as it does today.
  - When the thread cannot be started, the `Child` is dropped, as it is today. No panic.
- It lives in `koopagit-core` because a hook in `hooks.rs` spawns without waiting too. The module
  uses only `std`, so the core crate stays free of GUI and OS dependencies.
- The same code runs on every platform. On Windows there are no zombies, but waiting does no
  harm: the process handle is closed when the child exits instead of when `Child` is dropped.
  One code path needs no `cfg` and is tested on all three CI systems.
- Every spawn listed in the Background section changes from `.spawn()` to
  `koopagit_core::process::spawn_detached(&mut cmd)`, keeping its arguments, its error message
  and its fallback (for example `misc.rs` still shows the URL in a message box when the opener
  cannot start).
- Out of scope: `koopagit-shell` `actions.rs` spawns the launcher from the `koopagit-shell invoke`
  process, which exits right after, so its child is never a zombie of a long-lived process.
  The file manager extensions are not changed.

## Tests

- **Release on hide** (new test binary `crates/koopagit-dialogs/tests/long_lived.rs`, using the
  helpers in `tests/common/mod.rs`): show a small dialog (for example a `MessageBox`) with
  `show()`, as `msgbox.rs` does, call `keep_alive`, and keep a `Weak` of it. While it is shown,
  `settle_for(700)` leaves the weak upgradable. After `hide()`, `spin_until` holds once the weak
  no longer upgrades. Both dialog tests point `KOOPAGIT_SETTINGS` at a temporary file, as
  `window_memory.rs` does, so no window geometry is written to the real settings.
- **`on_done` after an early close** (same binary): `progress::start` a job that runs
  `git --version` in a temporary directory, hide the progress window and drop the handle at
  once, then `spin_until` holds once the `on_done` closure has run (an `Rc<Cell<bool>>` it sets).
- **Reaper** (unit test in `koopagit_core::process`): `reap` on a spawned `git --version` returns
  a join handle whose result is a successful exit status. `spawn_detached` on a program that does
  not exist returns an error.
- The tests in one binary share the event loop, so they take a shared lock (as `window_memory.rs`
  does) and run one at a time.
- The existing tests pass unchanged.

## To-dos

None.

## Decisions

### Decision 1: How does a kept window get released?

- **Keep the registry, and drop entries from a timer once their window is hidden.** No call site
  changes. A drop never happens inside a window's own callback.
- **Remove `keep_alive` and let Slint's own reference keep shown windows alive.** Less code, but
  the component is then dropped inside `hide()`, often while one of its own callbacks is still
  running.
- **Drop the entry in the window's close-requested handler.** Misses windows that hide
  themselves from code (Close buttons, post-command buttons, close on end).

**Recommended:** keep the registry, and drop entries from a timer once their window is hidden.
**Chosen:** keep the registry, and drop entries from a timer once their window is hidden.
**Why:** it catches every way a window hides, and a 500 ms timer costs nothing while no window is
registered.

### Decision 2: What happens to `on_done` when the progress window closed early?

- **Run it anyway.** The Working Tree list still reloads after Remove or Prune.
- **Remove it unrun.** The list stays stale until the person refreshes it.

**Recommended:** run it anyway.
**Chosen:** run it anyway.
**Why:** the job still ran, so the caller's follow-up (a list reload) is still right; closing the
progress window only hides its output.

### Decision 3: How are spawned children reaped?

- **One small thread per child that calls `wait()`.** Each child's status is read only by its own
  thread.
- **One shared thread that calls `waitpid(-1)` on Unix.** Fewer threads, but it would also take
  the exit status of children that `progress.rs`, `sync.rs` and others wait on themselves, and it
  needs `libc`.

**Recommended:** one small thread per child that calls `wait()`.
**Chosen:** one small thread per child that calls `wait()`.
**Why:** it cannot steal another wait's status, needs no new dependency, and a 64 KiB stack per
running viewer is cheap.

### Decision 4: Where does the reaper live, and on which platforms?

- **`koopagit_core::process`, the same code on every platform.** The dialogs and `hooks.rs` share
  it.
- **`koopagit-dialogs`, Unix only behind `cfg(unix)`.** Leaves `hooks.rs` unreaped and adds a
  second code path.

**Recommended:** `koopagit_core::process`, the same code on every platform.
**Chosen:** `koopagit_core::process`, the same code on every platform.
**Why:** `hooks.rs` in the core crate has the same leak, the module needs only `std`, and waiting
on Windows is harmless.
