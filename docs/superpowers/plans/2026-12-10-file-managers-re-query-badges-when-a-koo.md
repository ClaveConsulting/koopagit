# Plan: file managers re-query badges when a KoopaGit operation finishes (#70)

**Goal:** after a command that can change the working tree or the index ends, `koopagit-proc`
tells Explorer, Finder and Nautilus, and each of them drops its cached status for that working
tree and asks again.

**Spec:** `docs/superpowers/specs/2026-12-10-file-managers-re-query-badges-when-a-koo-design.md`

## Drift

- None that changes the design. The tree matches the spec's line references at e813605:
  `COMMANDS` and `main` in `crates/koopagit-proc/src/main.rs`, `cached_overlay` and
  `LAST_STATUS` in `crates/koopagit-explorer/src/com.rs`, `Expiring` in
  `crates/koopagit-shell/src/expiring.rs`, `_StatusCache` and `_finish_fetch` in the Nautilus
  script, `directoryStatus` and `fetchStatus` in `FinderSync.swift`.
- `refresh_root` takes the working tree as `Option<&Path>`. `main` passes `repo.workdir()` of
  the opened repository; a command whose `Needs` is `Nothing` but that found a repository
  (for example `repocreate` inside one) uses that working tree, as Part 1 says for "with a
  repository".

- Part 2 lists the Windows features `Win32_Foundation`, `Win32_System_Threading` and
  `Win32_UI_Shell`. In `windows-sys` 0.61, `CreateEventW` also needs `Win32_Security`, so the
  launcher enables it too.
- Slint builds `zbus` without its `blocking-api` feature. The launcher enables `async-io` and
  `blocking-api`, "the features its blocking connection needs" in Part 2's words. No crate is
  added to `Cargo.lock`, only the launcher's edges.
- `explorer_items` and `folders_under` are used only by the Windows notice, so they are marked
  as allowed dead code on the other targets.

## Global constraints

- `NOTIFYING` holds exactly the 29 names of Part 1; every other command sends nothing.
- Notify after `dispatch` returns, however it ended; the early returns before `dispatch` send
  nothing (Decision 3).
- `notify::changed(root, paths)` runs the platform code on a new thread and waits at most 2
  seconds; every error is ignored.
- OS code only behind `cfg(target_os)` in `crates/koopagit-proc/src/notify/{windows,macos,linux}.rs`;
  `koopagit-core` gains no dependency.
- Windows event name: `KoopaGitCacheInvalidationEvent` (auto-reset). Folder walk limit: 1000.
- macOS distributed notification name: `dev.koopagit.StatusChanged`, root as the `object` string.
- Linux D-Bus signal: path `/dev/koopagit/Shell`, interface `dev.koopagit.Shell`, member
  `StatusChanged`, body `(ay)` with the root's raw bytes, no trailing NUL, no destination.
- Affected folders (Finder and Nautilus): the root, a folder under it (`root + "/"` prefix),
  or the root's parent; checked against the root as sent and its resolved form.
- Nautilus `_asked` is bounded by `CACHE_SIZE` folders, least recently asked dropped first.
- CHANGELOG line, verbatim: "Explorer, Finder and Nautilus show the new overlays when a
  KoopaGit command that changes the working tree ends."
- Verify: `cargo fmt --all --check && cargo clippy --workspace --all-targets --locked -- -D warnings && cargo test --workspace --locked`.

## File list

- `crates/koopagit-proc/src/refresh.rs` (new): `NOTIFYING`, `refresh_root`, `explorer_items`,
  `folders_under`, with their unit tests.
- `crates/koopagit-proc/src/notify/mod.rs` (new): `changed`, the 2-second bounded thread.
- `crates/koopagit-proc/src/notify/windows.rs` (new): event, `SHCNE_UPDATEITEM`, `SHCNE_UPDATEDIR`.
- `crates/koopagit-proc/src/notify/macos.rs` (new): the distributed notification.
- `crates/koopagit-proc/src/notify/linux.rs` (new): the D-Bus signal.
- `crates/koopagit-proc/src/main.rs`: declares the modules, computes the root before
  `dispatch`, calls `notify::changed` after it; test that `NOTIFYING` is within `COMMANDS`.
- `crates/koopagit-proc/Cargo.toml`: per-OS dependencies (`windows-sys`, `core-foundation-sys`, `zbus`).
- `Cargo.lock`: the new edges.
- `crates/koopagit-shell/src/expiring.rs`: `clear`, with a test.
- `crates/koopagit-explorer/src/com.rs`, `crates/koopagit-explorer/Cargo.toml`: the event check
  in `cached_overlay`, the `Win32_System_Threading` feature.
- `integrations/macos/FinderSync/FinderSync.swift`: observed folders, the observer, re-badging.
- `integrations/nautilus/koopagit_nautilus.py`, `integrations/nautilus/test_koopagit_nautilus.py`:
  the signal subscription, `_asked`, `_stale`, `_StatusCache.drop`, with tests.
- `docs/divergences.md`, `integrations/nautilus/README.md`, `integrations/macos/README.md`,
  `CHANGELOG.md`: Part 6.

## Tasks

### Task 1: the launcher's notice

Deliverable: `koopagit-proc` decides which commands notify, for which working tree, and sends
the per-platform notice after `dispatch` returns.

Spec: Part 1, Part 2, Part 7.1; Decisions 1 to 4 and 7.

Files: `refresh.rs`, `notify/mod.rs`, `notify/windows.rs`, `notify/macos.rs`, `notify/linux.rs`,
`main.rs`, `crates/koopagit-proc/Cargo.toml`, `Cargo.lock`.

Interfaces: `refresh::NOTIFYING: &[&str]`; `refresh::refresh_root(command, workdir:
Option<&Path>, first_path: Option<&Path>, cwd: &Path) -> Option<PathBuf>`;
`refresh::explorer_items(root, paths: &[PathBuf]) -> Vec<PathBuf>` (pure, sorted, deduplicated);
`refresh::folders_under(root, limit) -> Vec<PathBuf>` (breadth-first, names sorted per folder,
skips `.git`, no symlinks); `notify::changed(root: &Path, paths: &[PathBuf])`. The Windows code
is checked with `cargo clippy --target x86_64-pc-windows-msvc` and the Linux code with the Linux
target where the build allows it.

### Task 2: the Explorer extension's cache reset

Deliverable: the Explorer extension clears its one-entry overlay cache when the launcher sets
`KoopaGitCacheInvalidationEvent`.

Spec: Part 3, Part 7.2; Decision 8.

Files: `crates/koopagit-shell/src/expiring.rs`, `crates/koopagit-explorer/src/com.rs`,
`crates/koopagit-explorer/Cargo.toml`.

Interfaces: `Expiring::clear(&mut self)`.

### Task 3: the Finder Sync extension's refresh

Deliverable: Finder drops the working tree's listings and sets the badges of the folders it
shows when `dev.koopagit.StatusChanged` arrives.

Spec: Part 4, Part 7.4; Decision 6.

Files: `integrations/macos/FinderSync/FinderSync.swift`. Checked by compiling with
`integrations/macos/build.sh`.

Interfaces: `fetchStatus` returns the listed paths with the statuses.

### Task 4: the Nautilus extension's refresh and the docs

Deliverable: Nautilus drops the listings and re-asks for the files it showed when the
`dev.koopagit.Shell.StatusChanged` signal arrives; the docs and changelog describe the refresh.

Spec: Part 5, Part 6, Part 7.3; Decision 5.

Files: `integrations/nautilus/koopagit_nautilus.py`, `integrations/nautilus/test_koopagit_nautilus.py`,
`docs/divergences.md`, `integrations/nautilus/README.md`, `integrations/macos/README.md`,
`CHANGELOG.md`.

Interfaces: `_StatusCache.drop(directory)`; `KoopaGitExtension._on_status_changed(...)` as the
Gio signal callback; `_affected(directory, roots)` as the shared folder rule.

## Spec coverage

- Goal and Upstream behaviour: Tasks 1 to 4 together.
- Part 1 (pure logic, `main.rs` wiring): Task 1.
- Part 2 (per-platform notice): Task 1.
- Part 3 (Explorer): Task 2.
- Part 4 (Finder): Task 3.
- Part 5 (Nautilus): Task 4.
- Part 6 (docs): Task 4.
- Part 7 tests: 7.1 in Task 1, 7.2 in Task 2, 7.3 in Task 4, 7.4 in Task 3.
- To-dos (manual checks in Explorer, Finder, Nautilus): sent in the outcome, not built.
