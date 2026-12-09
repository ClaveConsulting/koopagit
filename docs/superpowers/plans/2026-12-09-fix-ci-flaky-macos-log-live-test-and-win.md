# Plan: fix CI (flaky log_live test, windows 0.101)

## Goal

Make the macOS `log_live` test reliable and make `koopagit-explorer` build on `windows` / `windows-core` 0.101.

## Spec

`docs/superpowers/specs/2026-12-09-fix-ci-flaky-macos-log-live-test-and-win-design.md`. Part 1 is the test helper fix. Part 2 is the 0.101 bump.

## Drift

None found. The tree matches the spec's description (two copies of `spin_until`, `RefCell<MenuState>` at `crates/koopagit-explorer/src/lib.rs`).

## Global constraints

- Do not raise the 10 s timeout and do not remove or weaken any check in `log_live`.
- `spin_until` quits the event loop exactly once per call, and panics with "the event loop quit before the condition held or the timeout ran out" on an early return.
- The shared timed helper is `settle_for(ms)`. `diffpane.rs` keeps its own `settle()`.
- Only `windows` and `windows-core` (and the `windows-*` crates they pull in) change in `Cargo.lock`.
- A poisoned lock is recovered with `PoisonError::into_inner`.
- Final check: `cargo fmt --all --check`, clippy with `-D warnings`, `cargo test --workspace --locked`.

## File list

- `crates/koopagit-dialogs/tests/common/mod.rs`: gains shared `spin_until` and `settle_for`.
- `crates/koopagit-dialogs/tests/log_live.rs`: drops its helper copies, calls `settle_for`.
- `crates/koopagit-dialogs/tests/compare_live.rs`: drops its helper copy.
- `crates/koopagit-explorer/Cargo.toml`: `windows` and `windows-core` at 0.101.
- `crates/koopagit-explorer/src/lib.rs`: `ContextMenuHandler.state` becomes a `Mutex`.
- `Cargo.lock`: only the windows crates.

## Tasks

### Task 1: the shared, single-quit test helper

Deliverable: `spin_until` and `settle_for` live in `tests/common/mod.rs`, quit once, and panic on an early return; both live tests use them. Implements spec Part 1, Fix items 1 to 4.
Files: the three test files above.
Interfaces: `spin_until(done: impl Fn() -> bool + 'static) -> bool` and `settle_for(ms: u64)`, both exported through `common::*`.
Check: `log_live` and `compare_live` pass, and `log_live` passes 30 runs in a row.

### Task 2: windows 0.101 and a Mutex for menu state

Deliverable: the explorer crate type-checks and lints clean for `x86_64-pc-windows-msvc` on 0.101. Implements spec Part 2.
Files: `Cargo.toml` of the explorer crate, its `src/lib.rs`, `Cargo.lock`.
Interfaces: none for other tasks.
Check: `cargo check` and `cargo clippy --all-targets -D warnings` for the windows target, with `--locked`.
