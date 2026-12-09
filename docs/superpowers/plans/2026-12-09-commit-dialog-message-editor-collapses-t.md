# Plan: the Commit dialog's message editor fills its group box

**Goal:** The message editor in the Commit dialog fills the "Message:" group box on every widget style.

**Spec:** docs/superpowers/specs/2026-12-09-commit-dialog-message-editor-collapses-t-design.md (sections Change and Verification).

**Drift:** `commit.slint` and `viewers.slint` match the spec. One change: the test needs Slint debug info, which the compiler does not emit. A person chose (issue #14 answer A) a `debug-info` feature on `koopagit-ui`. Its `build.rs` reads the feature, and `koopagit-dialogs` enables it as a dev-dependency. Shipped binaries are unchanged. The `build.rs` constraint below applies only to the manual style switch.

**Global constraints:**
- Change nothing beyond the two size lines, their comment and the new test.
- The temporary style switch in `crates/koopagit-ui/build.rs` for the manual check is reverted. The only committed `build.rs` change is the debug-info feature.
- Nothing is added to `docs/divergences.md`.
- The test asserts size (width at least 200, height at least 60 logical pixels), not typing.

**File list:**
- `crates/koopagit-dialogs/tests/commit_layout.rs`: new regression test that measures the message editor.
- `crates/koopagit-ui/Cargo.toml`, `crates/koopagit-ui/build.rs`, `crates/koopagit-dialogs/Cargo.toml`: the `debug-info` feature and its dev-dependency use.
- `crates/koopagit-ui/ui/commit.slint`: bind the editor's width and height to its parent, with a comment.

## Tasks

### Task 1: the message editor size
Deliverable: the editor fills the group box, guarded by a test that fails without the fix. Implements the spec's Change steps 1 and 2. The test is written first and must fail on the current tree. Files: both in the file list. Produces no interfaces for later work.
