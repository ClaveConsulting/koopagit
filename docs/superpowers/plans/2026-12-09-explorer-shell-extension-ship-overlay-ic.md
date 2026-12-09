# Task plan: Explorer shell extension — overlay icons, slot fallback, self-registration, more shell classes

**Goal:** the Windows Explorer extension ships its overlay icons, falls back between overlay slots as
TortoiseGit does, registers itself with `regsvr32` (per machine or per user), covers every shell
class upstream registers, and answers `GetCommandString`.

**Spec:** `docs/superpowers/specs/2026-12-09-explorer-shell-extension-ship-overlay-ic-design.md`

## Drift

- The tree matches the spec's account (lines from b9ad728 still hold after #38).
- Part 8 says the scope follows "is `$Dest` writable without admin rights". An elevated process
  cannot test that, and a person who starts the installer as administrator finds Program Files
  writable. The installer therefore decides the scope once, in the non-elevated process: per user
  when the destination is writable and the person is not an administrator, or when the destination
  lies under `%LOCALAPPDATA%` or `%USERPROFILE%`; per machine otherwise. The elevated step always
  receives the scope as a parameter.
- This Linux machine cannot run the Windows tests (`com.rs` `#[cfg(test)]`). The build type-checks
  and runs clippy for `x86_64-pc-windows-msvc`; the `windows-latest` CI job runs the tests.

## Global constraints

- Product name "KoopaGit" in user-visible strings; CLSIDs unchanged
  (`{5e1a8f00-6b4c-4d1f-9a2e-7c0d3b1e4a00}` and `5e1a8f01…09`).
- Overlay key names `  koopagit<i+1><Name>` (two leading spaces), `Overlay::ALL` order.
- `MENU_CLASSES`: `*`, `Directory`, `Directory\Background`, `Drive`, `Folder`, `lnkfile`,
  `InternetShortcut`, `LibraryFolder`, `LibraryFolder\background`.
- Fallback chain is one step only (Decision 4).
- Default help text: `no description for this command is available`.
- Icons: badge diameter 9/16, bottom-left, ring 1.5/16, 4×4 sampling, sizes 16/24/32/48 DIB then
  256 PNG; standard-library Python only.
- No new crate dependency. COM exports stay `#[unsafe(no_mangle)] pub extern "system"`, inside a
  panic guard.
- Every change passes `cargo fmt --all --check`, clippy with `-D warnings`, `cargo test`.

## File list

- `crates/koopagit-shell/src/overlay.rs` — `OverlaySet`, `OverlaySettings.loaded`, fallback chain.
- `crates/koopagit-explorer/Cargo.toml` — `koopagit-shell` for every platform; any missing feature.
- `crates/koopagit-explorer/src/lib.rs` — module root: `registry` everywhere, `com` on Windows.
- `crates/koopagit-explorer/src/registry.rs` — CLSIDs, class list, key and removal lists.
- `crates/koopagit-explorer/src/com.rs` — today's COM code plus Parts 4, 6 and 7.
- `crates/koopagit-explorer/icons/generate.py` and the nine `*Icon.ico` files.
- `crates/koopagit-explorer/tests/icons.rs` — ICO structure test.
- `crates/koopagit-explorer/register.reg`, `unregister.reg` — deleted.
- `install.ps1` — icons copy, `regsvr32` registration and scoped uninstall.
- `crates/koopagit-explorer/README.md`, `README.md`, `docs/divergences.md` — documentation.

## Tasks

### Task 1: overlay slot fallback chain

Deliverable: `overlay_for` falls back one step when a slot is not loaded, and the Explorer
extension tells it which slots Explorer loaded.
Spec: Part 3, Part 4, Tests 1.
Files: `koopagit-shell/src/overlay.rs`, `koopagit-explorer/src/lib.rs` (still the Windows body).
Interfaces: `OverlaySet` (`ALL`, `EMPTY`, `contains(Overlay) -> bool`, `with(Overlay) -> OverlaySet`),
`OverlaySettings.loaded: OverlaySet`; a `LOADED: AtomicU16` set by `GetOverlayInfo` and read by
`cached_overlay`.

### Task 2: crate layout and registry key list

Deliverable: `lib.rs` becomes a module root, the Windows body moves to `com.rs`, and a
platform-neutral `registry` module lists every key and removal.
Spec: Part 1, Part 5, Tests 2.
Files: `Cargo.toml`, `src/lib.rs`, `src/com.rs`, `src/registry.rs`.
Interfaces: `CONTEXT_MENU_CLSID`, `OVERLAY_CLSIDS`, `MENU_CLASSES`, `Scope`, `Root`, `Key`,
`Removal`, `clsid_string(u128) -> String`, `register_keys(Scope, &str) -> Vec<Key>`,
`unregister_keys(Scope) -> Vec<Removal>`; `com.rs` builds its GUIDs from them.

### Task 3: context menu verbs, help text, duplicate guard and shortcut targets

Deliverable: `GetCommandString` answers help text and verbs, `InvokeCommand` takes a verb, the menu
is never inserted twice, a shortcut's verbs-only menu checks its target, and the background path
has no length limit.
Spec: Part 7, Tests 4, documentation rows "Context menu verbs and duplicate guard" and the README
"Behaviour" bullets for help text, verbs and the guard.
Files: `src/com.rs`, `crates/koopagit-explorer/README.md`, `docs/divergences.md`.
Interfaces: `MenuEntry { action, verb, help }`; `copy_utf16(&str, &mut [u16])` and
`copy_utf8(&str, &mut [u8])` truncating helpers; `menu_has_marker(HMENU) -> bool`.
This task lands before the new classes are registered (task 4), so no build shows a doubled menu.

### Task 4: self-registration and the installer

Deliverable: the DLL writes and removes its own keys for all users or the current user, the
installer uses `regsvr32`, and the `.reg` templates are gone.
Spec: Part 6, Part 8, goal 3 and 4, documentation for "Register", `README.md` 260-290 and the
"Overlay mechanism" and "Per-user registration" rows.
Files: `src/com.rs`, `install.ps1`, `register.reg` and `unregister.reg` (deleted), the three docs.
Interfaces: exports `DllRegisterServer`, `DllUnregisterServer`, `DllInstall(BOOL, PCWSTR)`;
installer helpers `Invoke-Regsvr32` and the scope parameter of `Install-Files`.

### Task 5: overlay icons

Deliverable: the nine generated `.ico` files and their generator are committed, the installer copies
them next to the DLL, and a test checks their structure.
Spec: Part 2, Tests 3 and 5, documentation "Layout" and the "Overlay icon set" row.
Files: `icons/generate.py`, `icons/*Icon.ico`, `tests/icons.rs`, `install.ps1`, the crate README,
`docs/divergences.md`.
Interfaces: none for later tasks.

## Spec coverage

Goal 1 / Part 2: task 5. Goal 2 / Parts 3-4: task 1. Goal 3 / Parts 6, 8: task 4. Goal 4: the class
list in task 2, registered in task 4, guarded in task 3. Goals 5-6 / Part 7: task 3. Part 1, Part 5:
task 2. Documentation: split across tasks 3, 4 and 5. Tests 1-5: tasks 1, 2, 5, 3, 5.

## To-dos

- A person tests the extension on a real Windows 10 or 11 machine after the merge (spec `## To-dos`).
