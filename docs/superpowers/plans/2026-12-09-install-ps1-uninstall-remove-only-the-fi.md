# Plan: install.ps1 -Uninstall removes only KoopaGit's files

**Goal:** Uninstall deletes a fixed list of KoopaGit file names, and the folder only when it is empty.

**Spec:** docs/superpowers/specs/2026-12-09-install-ps1-uninstall-remove-only-the-fi-design.md

**Drift:** none. The tree matches the spec.

**Global constraints**
- Every `Remove-Item` in the uninstall path uses `-LiteralPath` and never `-Recurse`.
- Messages use the exact copy from the spec.

**Files**
- install.ps1: adds `$OverlayIcons` and `Get-KoopaGitFiles`, rewrites the folder block of `Uninstall-Files`, narrows install's `.old-` cleanup, updates the uninstall confirmation text and the elevated step label.
- crates/koopagit-explorer/tests/install_uninstall.rs: Windows-only test for the three cases.
- crates/koopagit-explorer/Cargo.toml and Cargo.lock: `tempfile` dev-dependency.

## Tasks

### Task 1: Safe uninstall and its test
Deliverable: uninstall removes only KoopaGit's files, with a Windows integration test. Implements every section of the spec. Produces `Get-KoopaGitFiles($dest)`, which returns the full paths of KoopaGit files in a folder.
