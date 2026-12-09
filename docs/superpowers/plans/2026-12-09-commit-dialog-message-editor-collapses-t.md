# Plan: the Commit dialog's message editor fills its group box

**Goal:** The message editor in the Commit dialog fills the "Message:" group box on every widget style.

**Spec:** docs/superpowers/specs/2026-12-09-commit-dialog-message-editor-collapses-t-design.md (sections Change and Verification).

**Drift:** None. `commit.slint` and `viewers.slint` match the spec's description.

**Global constraints:**
- Change nothing beyond the two size lines, their comment and the new test.
- Do not edit `crates/koopagit-ui/build.rs` in any commit. The style switch for the manual check is reverted.
- Nothing is added to `docs/divergences.md`.
- The test asserts size (width at least 200, height at least 60 logical pixels), not typing.

**File list:**
- `crates/koopagit-dialogs/tests/commit_layout.rs`: new regression test that measures the message editor.
- `crates/koopagit-ui/ui/commit.slint`: bind the editor's width and height to its parent, with a comment.

## Tasks

### Task 1: the message editor size
Deliverable: the editor fills the group box, guarded by a test that fails without the fix. Implements the spec's Change steps 1 and 2. The test is written first and must fail on the current tree. Files: both in the file list. Produces no interfaces for later work.
