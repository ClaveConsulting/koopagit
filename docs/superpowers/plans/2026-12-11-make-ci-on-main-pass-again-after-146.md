# Plan: Make CI on main pass again after #146

**Goal:** Clippy on the Windows target passes, by compiling Unix-only test helpers out there.

**Spec:** docs/superpowers/specs/2026-12-11-make-ci-on-main-pass-again-after-146-design.md

**Drift:** None. The tree matches the spec.

**Global constraints:** Change only the `tests` module of `crates/koopagit-proc/src/update.rs`. Use `#[cfg(unix)]`, not `allow(dead_code)`. No workflow change.

## File list

- `crates/koopagit-proc/src/update.rs`: add `#[cfg(unix)]` to the Unix-only test helpers and the `user` field.

## Tasks

### Task 1: Unix-only test helpers

Deliverable: the helpers used only by Unix tests are compiled only on Unix. Implements "Code changes" and "Verification". Produces no interfaces.
