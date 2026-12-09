# Plan: skip koopagit-ui's test harness

**Goal:** Cargo compiles `koopagit-ui` once, as a library, not again as a unit-test harness.

**Spec:** docs/superpowers/specs/2026-12-09-ci-stop-compiling-koopagit-ui-s-empty-un-design.md (section Change).

**Drift:** None.

**Global constraints:** Nothing else changes. No workflow edits.

**File list:**
- `crates/koopagit-ui/Cargo.toml`: add a commented `[lib]` section with `test = false` and `doctest = false`.

## Tasks

### Task 1: the lib section
Deliverable: the `[lib]` section in the crate manifest. Implements the spec's Change section. Produces no interfaces. A test cannot assert this, so the check is that `cargo test --workspace` no longer builds a harness for `koopagit-ui`.
