# Long-lived windows: release closed child windows and reap spawned children

## Goal

A Log, Commit or Working Tree window left open all day no longer grows: hidden child windows are
released, `on_done` callbacks always run, and spawned children are waited on.

## Spec

`docs/superpowers/specs/2026-12-09-long-lived-windows-release-closed-child--design.md`. Sections
cited below are its Design parts 1 to 3 and its Tests section.

## Drift

- The spec gives `reap` the return type `JoinHandle<io::Result<ExitStatus>>` and also says a thread
  that cannot start must not panic. Both cannot hold, because the thread builder fails without a
  handle to return. The build returns `io::Result<JoinHandle<...>>`. `spawn_detached` ignores the
  error, so no caller sees a difference.
- `editor.rs` and `osopen.rs` returned `io::Result<()>` from `.spawn().map(drop)`. They now return
  the result of `spawn_detached`, which has the same type.

## Global constraints

- No change a person can see. No entry in `docs/divergences.md`.
- `koopagit-core` stays free of GUI and OS dependencies: the new module uses only `std`.
- The reaper thread is named `koopagit-reaper` and has a 64 KiB stack.
- The sweep timer interval is 500 ms. `keep_alive` never drops a window itself.
- Tests in one binary share the Slint event loop, so they take a shared lock.
- Tests that open windows point `KOOPAGIT_SETTINGS` at a temporary file.
- Finish with `cargo fmt`, `cargo clippy` with `-D warnings` and `cargo test` on the workspace.

## File list

- `crates/koopagit-core/src/process.rs` (new): `reap` and `spawn_detached`, with unit tests.
- `crates/koopagit-core/src/lib.rs`: declares the module.
- `crates/koopagit-core/src/hooks.rs`: the hook with `wait` off uses `spawn_detached`.
- `crates/koopagit-dialogs/src/{lib,diffcmd,applypatch,logactions,filelist_actions,osopen,misc,editor,sendmail}.rs`:
  every unwaited spawn uses `spawn_detached`, with the same arguments, error text and fallback.
- `crates/koopagit-dialogs/src/nonmodal.rs`: registry of component handles, swept by a timer.
- `crates/koopagit-dialogs/src/progress.rs`: `on_done` is queued apart from the window update.
- `crates/koopagit-dialogs/tests/long_lived.rs` (new): release on hide, and `on_done` after early close.

## Tasks

### Task 1: the process reaper

Deliverable: `koopagit_core::process` and every unwaited spawn in the core and dialogs crates uses
it. Spec: Design 3, the reaper test. Files: `process.rs`, `lib.rs`, `hooks.rs`, and the dialogs
files listed above. Produces `reap(child)` returning the join handle in an `io::Result`, and
`spawn_detached(&mut Command)` returning `io::Result<()>`.

### Task 2: release hidden windows in keep_alive

Deliverable: `keep_alive` takes a `ComponentHandle`, keeps entries in a registry and drops the ones
whose window is hidden, from a 500 ms timer only. Spec: Design 1, the release-on-hide test. Files:
`nonmodal.rs`, `tests/long_lived.rs`. Produces the new bound on `keep_alive`; no call site changes.

### Task 3: on_done runs after an early close

Deliverable: the worker queues the `on_done` callback with `invoke_from_event_loop` before the
window update, so it runs whether or not the progress window still exists. Spec: Design 2, the
`on_done` test. Files: `progress.rs`, `tests/long_lived.rs`. `progress::run` is unchanged.

## Spec coverage

Design 1 is task 2. Design 2 is task 3. Design 3 is task 1. The Tests section is split by task as
named above. The spec has no to-dos.
