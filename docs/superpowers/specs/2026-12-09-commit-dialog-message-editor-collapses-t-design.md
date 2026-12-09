# Commit dialog: message editor collapses to zero size

Issue: #14

## Goal

In the Commit dialog, the message editor fills the "Message:" group box. A person can click into it and type a commit message. This holds on every widget style (fluent on Linux and Windows, cupertino on macOS) and every theme (Classic, Light, Dark). TortoiseGit's Commit dialog has the same editor filling its message area, so this restores parity. Nothing is added to `docs/divergences.md`.

## Cause

In `crates/koopagit-ui/ui/commit.slint`, the editor `msg := TextEdit` is the child of a `DynMenuArea`, which inherits Slint's `ContextMenuArea`. `ContextMenuArea` is not a layout, so it gives its child the child's preferred size. Slint's fluent `TextEdit` has no preferred size, so the editor is 0×0 and is not drawn. With cupertino it shrinks to a dot in the middle of the group box.

`crates/koopagit-ui/ui/viewers.slint` (the merged-text pane, about line 288) uses the same `DynMenuArea` and `TextEdit` pair correctly. It sets `width: parent.width; height: parent.height;` on the `TextEdit`.

## Change

1. In `crates/koopagit-ui/ui/commit.slint`, add `width: parent.width;` and `height: parent.height;` to `msg := TextEdit`. Add a one-line comment above them: a `ContextMenuArea` is not a layout, so the editor must size itself to the area, or it collapses.
2. Add a regression test in `crates/koopagit-dialogs/tests/`, in a new file `commit_layout.rs`. It uses `mod common;` and `init()` as the other test files do. The test:
   - creates a `CommitDialog`, sets `message` to a unique text such as `"layout probe"`, and calls `show()`;
   - finds the message editor with `i-slint-backend-testing`'s `ElementHandle` queries: the descendant of the window whose accessible role is text input and whose accessible value is that text;
   - asserts that the editor's width is at least 200 logical pixels and its height at least 60 logical pixels.

   CI runs the tests on Linux, Windows and macOS, so the test covers fluent and cupertino. Before the fix it fails on fluent (size 0×0) and on cupertino (a dot). The default window size gives the Message group box more room than these limits.

   If `ElementHandle` cannot find the editor by role and value, find it another way through `ElementHandle` (for example the largest text-input element), but keep the size assertion. Do not replace the size check with a typing check: typing already works with the 0×0 editor, because the editor has keyboard focus.
3. Change nothing else. The other `DynMenuArea` uses wrap a `TouchArea` (which fills its parent) or set explicit sizes, so they are not affected.

## Verification

- The new test passes, and fails when the two lines from step 1 are removed.
- A manual look, as in the issue: on macOS, switch the style in `crates/koopagit-ui/build.rs` to `"fluent"` for a moment, build `koopagit-proc`, and render the dialog with `KOOPAGIT_THEME=dark KOOPAGIT_SNAPSHOT=/tmp/commit.png ./target/debug/koopagit-proc /command:commit /path:<repo with untracked files>`. A bordered editor fills the Message area. Do the same with cupertino. Restore `build.rs` before committing; the build commits no change to it.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked` pass.

## To-dos

None.

## Decisions

### Decision 1: How does the editor get its size?

- **Bind `width` and `height` to the parent on the `TextEdit`.** Two lines, the same as the working pane in `viewers.slint`.
- **Make `DynMenuArea` lay out its children.** `DynMenuArea` is generated from Rust (`menus::slint_template()`), and every other use already sizes its child. A change there touches all menus for one bug.
- **Give the `TextEdit` a preferred size.** The editor would still not follow the group box when the window is resized.

**Recommended:** bind `width` and `height` to the parent.
**Chosen:** bind `width` and `height` to the parent.
**Why:** it is the fix the repository already uses for the same pattern, and it touches only the broken dialog.

### Decision 2: How is the fix guarded against coming back?

- **A test that measures the editor's size.** It fails on the bug itself, on both styles that CI runs.
- **A test that types into the editor.** It passes even with the bug, because the 0×0 editor still has keyboard focus.
- **No new test, only the manual snapshot check.** Nothing stops the bug from returning.

**Recommended:** a test that measures the editor's size.
**Chosen:** a test that measures the editor's size.
**Why:** it is the only option of the three that fails while the editor is invisible.
