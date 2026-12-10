# Explorer shell extension: ship overlay icons, slot fallback chain, self-registration and the missing shell classes

Issue: #71

## Goal

The Windows Explorer extension (`crates/koopagit-explorer`) can show overlays and can be registered
without editing a template:

1. The nine overlay icons `icons\<Name>Icon.ico` are in the repository. They are generated from the
   same artwork as the Nautilus emblems and the Finder badges. `install.ps1` copies them next to the
   DLL.
2. The overlay slot fallback chain of `docs/spec/spec-shell.md` §2.2 works. When Explorer did not
   load a handler (the 15-handler limit), its state falls back as upstream does (for example Added
   to Modified) instead of showing nothing.
3. The DLL registers and unregisters itself. `DllRegisterServer` / `DllUnregisterServer` write and
   remove every key for all users (HKLM). `DllInstall` with the command line `user` does the same
   for the current user only (HKCU), with no admin rights. `register.reg` and `unregister.reg` are
   deleted. `install.ps1` runs `regsvr32`.
4. Registration covers the classes upstream registers: `*`, `Directory`, `Directory\Background`,
   `Drive`, `Folder`, `lnkfile`, `InternetShortcut`, `LibraryFolder` and `LibraryFolder\background`.
   Because a folder now matches two classes, the menu is never inserted twice (spec-shell §1.1
   exit 11), and a shortcut's verbs-only menu follows spec-shell §1.1 exit 10.
5. `GetCommandString` returns the entry's help text (status bar) and a verb, and `InvokeCommand`
   accepts that verb.
6. The background folder path has no 260-character limit.

Platform-neutral logic (the fallback chain, the registry key list) has unit tests that run on every
platform. The crate keeps building and testing on the `windows-latest` CI job (`ci.yml`, "clippy +
test" matrix), which already runs `cargo test --workspace`.

Line numbers below are from `main` at b9ad728, after #38 (panic guard, expiring cache) was merged.

Out of scope: the Windows 11 `IExplorerCommand` menu, the right-drag menu and menu icons (documented
divergences), and what #38 covered.

## Upstream behaviour (TortoiseGit)

- **Overlays.** `IsMemberOf` answers S_OK from exactly one handler per path. A handler is "loaded"
  when Explorer called its `GetOverlayInfo`. Unloaded slots fall back as in spec-shell §2.2. The
  icon files come from the separate TortoiseOverlays package.
- **Registration.** The MSI installer writes the keys, per machine. The context-menu handler is
  registered for the nine classes listed in the goal.
- **`GetCommandString`** (`ContextMenu.cpp`): an unknown id returns `E_INVALIDARG`.
  `GCS_HELPTEXTA` / `GCS_HELPTEXTW` copy the entry's description (`IDS_MENUDESC*`, falling back to
  `IDS_MENUDESCDEFAULT`, "no description for this command is available"). `GCS_VERBA` /
  `GCS_VERBW` copy the entry's verb. Every other flag returns `E_INVALIDARG`.
- **Verbs.** `InsertGitMenu` builds the verb from the menu text (`"Git "` + label for top entries)
  with the first `&` removed, and records it for top and submenu entries.
- **`InvokeCommand`** with a string verb (`HIWORD(lpVerb) != 0`) looks the ANSI `lpVerb` up by exact
  match. An unknown verb returns `E_INVALIDARG`. Upstream does not read `lpVerbW`.
- **Duplicate guard.** `QueryContextMenu` scans the menu for an item whose `dwItemData` is the
  address of `g_MenuIDString` and returns early when it finds one. Upstream marks only the folder
  background submenu.

## Design

### Part 1: crate layout

`crates/koopagit-explorer/src/lib.rs` stops being `#![cfg(windows)]` as a whole:

```rust
pub mod registry;      // every platform: the key list, CLSIDs
#[cfg(windows)]
mod com;               // today's lib.rs body: COM classes and DLL exports
```

- Today's Windows code moves to `src/com.rs` unchanged, apart from the parts below. The DLL exports
  keep `#[unsafe(no_mangle)] pub extern "system"`, so they stay exported from the `cdylib`.
- `Cargo.toml`: `koopagit-shell` moves from the Windows-only dependencies to `[dependencies]`,
  because `registry` uses `Overlay::ALL` and `Overlay::icon_name`. `koopagit-core` and the
  `windows` crates stay Windows-only. The new calls (`SHGetNameFromIDList`, `SHChangeNotify`,
  `IShellLinkW`, `CoTaskMemFree`, `CoCreateInstance`, `IPersistFile`, the registry functions) sit
  in features the crate already enables (`Win32_UI_Shell`, `Win32_System_Com`,
  `Win32_System_Registry`); a missing feature flag is added to the same `windows` dependency. No
  new crate is added.
- On Linux and macOS the crate builds a `cdylib` with nothing exported. That is harmless.

### Part 2: overlay icons

New directory `crates/koopagit-explorer/icons/` holds:

- `ConflictIcon.ico`, `ModifiedIcon.ico`, `DeletedIcon.ico`, `ReadOnlyIcon.ico`, `LockedIcon.ico`,
  `AddedIcon.ico`, `NormalIcon.ico`, `IgnoredIcon.ico`, `UnversionedIcon.ico` (the names that
  `Overlay::icon_name` gives, plus `Icon.ico`), committed as binary files;
- `generate.py`, the script that made them.

`generate.py` uses only the Python 3 standard library (`struct`, `zlib`, `math`, `re`, `pathlib`),
so it runs on any machine with `python3` and gives the same bytes every time:

- **Colour.** For each overlay it reads the circle's `fill="#rrggbb"` from
  `integrations/nautilus/emblems/emblem-koopagit-<id>.svg` (`<id>` from `Overlay::id`). The palette
  therefore has one source.
- **Shape.** The same badge as the emblems: a filled circle in that colour with a white ring
  (ring width 1.5/16 of the badge, as in the SVG), and a white glyph: `!` Conflict, `✱` Modified,
  `✕` Deleted, `R` ReadOnly, `■` Locked, `+` Added, `✓` Normal, `∅` Ignored, `?` Unversioned. The
  glyphs are drawn from straight strokes, arcs and rectangles in the script, not from a font, so
  the result does not depend on the fonts a machine has.
- **Placement.** An overlay icon is a full-size, mostly transparent image that Explorer draws over
  the item's icon. The badge sits in the bottom-left corner, touching the left and bottom edges,
  with a diameter of 9/16 of the image (9 px at 16 px).
- **Anti-aliasing.** Each pixel's coverage is sampled on a 4×4 grid.
- **Sizes.** 16, 24, 32 and 48 px as 32-bit BGRA DIB entries (with an all-zero AND mask), and
  256 px as a PNG entry (zlib-compressed with the standard library). Entries are written in that
  order.
- `python3 crates/koopagit-explorer/icons/generate.py` writes the nine files next to itself.
  `--check` regenerates in memory and exits 1 when a committed file differs.

`install.ps1`, `Install-Files`, copies `crates\koopagit-explorer\icons\*.ico` into `$dest\icons\`
with `Copy-Replacing`, every time (also when the extension is not registered, so registering later
finds them). `GetOverlayInfo` already loads `<dll dir>\icons\<Name>Icon.ico`.

### Part 3: slot fallback chain (platform-neutral, `koopagit-shell`)

In `crates/koopagit-shell/src/overlay.rs`:

```rust
/// A set of overlay slots (bit i = Overlay::ALL[i]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlaySet(u16);
impl OverlaySet {
    pub const ALL: OverlaySet;      // all nine
    pub const EMPTY: OverlaySet;
    pub fn contains(self, o: Overlay) -> bool;
    pub fn with(self, o: Overlay) -> OverlaySet;
}
```

`OverlaySettings` gains `pub loaded: OverlaySet`. `Default` and `from_settings` set it to
`OverlaySet::ALL`, so Nautilus and Finder (no slot limit) are unchanged.

`overlay_for` keeps its signature and applies the chain with `s.loaded`. One step only, as the
spec-shell §2.2 table says:

| Status (after folders turn Added/Deleted into Modified) | Overlay |
|---|---|
| None, Unknown | none |
| Unversioned | Unversioned if `show_unversioned`, else none |
| Ignored | Ignored if `show_ignored`, else none |
| Normal | Locked if skip-worktree and Locked is loaded; else ReadOnly if assume-valid and ReadOnly is loaded; else Normal |
| Deleted | Deleted if loaded, else Modified |
| Modified | Modified if loaded, else Normal |
| Added | Added if loaded, else Modified |
| Conflicted | Conflict if loaded, else Modified |

The result can be a slot that is not loaded either (for example Added when neither Added nor
Modified is loaded gives Modified). That handler is never asked, so nothing shows, as upstream.
Unversioned and Ignored have no fallback. The excluded-path and cache-type-0 branches of
`overlays_for_paths` keep returning Normal: when Normal is not loaded, nothing shows, as upstream.

Exactly one overlay is chosen per path, so exactly one handler answers S_OK (spec-shell §2.1).

### Part 4: loaded slots in the Explorer extension

In `com.rs`:

- `static LOADED: AtomicU16`, bit i = `Overlay::ALL[i]`, starts at 0.
- `GetOverlayInfo` sets its own bit (`fetch_or`, `Relaxed`) before returning `Ok`. Explorer calls
  it only for the handlers it loaded.
- `cached_overlay` takes `overlay_settings()` and sets `settings.loaded` to the current `LOADED`
  value before calling `overlay_for_path`. The two-second settings cache is unchanged; the loaded
  set is read on every miss.
- The one-entry status cache keeps storing the overlay after the fallback. The loaded set only
  grows while Explorer starts, and the entry expires after one second.

### Part 5: registry key list (platform-neutral, `koopagit-explorer/src/registry.rs`)

```rust
pub const CONTEXT_MENU_CLSID: u128 = 0x5e1a8f00_6b4c_4d1f_9a2e_7c0d3b1e4a00;
pub const OVERLAY_CLSIDS: [u128; 9] = [/* today's values, Overlay::ALL order */];
pub const MENU_CLASSES: [&str; 9] = [
    "*", "Directory", "Directory\\Background", "Drive", "Folder",
    "lnkfile", "InternetShortcut", "LibraryFolder", "LibraryFolder\\background",
];

pub enum Scope { Machine, User }
pub enum Root { LocalMachine, CurrentUser }

/// A key to create, with its REG_SZ values ("" names the default value).
pub struct Key { pub root: Root, pub path: String, pub values: Vec<(String, String)> }
pub enum Removal {
    /// Delete this key and everything under it.
    Tree { root: Root, path: String },
    /// Delete one value, keep the key.
    Value { root: Root, path: String, name: String },
}

pub fn clsid_string(clsid: u128) -> String;           // "{5e1a8f00-6b4c-4d1f-9a2e-7c0d3b1e4a00}"
pub fn register_keys(scope: Scope, dll: &str) -> Vec<Key>;
pub fn unregister_keys(scope: Scope) -> Vec<Removal>;
```

`com.rs` builds its `GUID` constants with `GUID::from_u128` from these values. The CLSIDs do not
change, so an install made with the old `register.reg` is overwritten and removed by the new code.

With `root` = `LocalMachine` for `Machine` and `CurrentUser` for `User`, and
`classes` = `Software\Classes` under that root, `register_keys` returns, in this order:

1. For the menu CLSID and each overlay CLSID: `classes\CLSID\{clsid}` with default value = name,
   and `classes\CLSID\{clsid}\InprocServer32` with default value = `dll` and
   `ThreadingModel` = `Apartment`. Names: `KoopaGit context menu`, and `KoopaGit <Name> overlay`
   with `<Name>` from `Overlay::icon_name`.
2. For each class in `MENU_CLASSES`: `classes\<class>\shellex\ContextMenuHandlers\koopagit` with
   default value = the menu CLSID string.
3. For each overlay i (0-based, `Overlay::ALL` order):
   `SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\ShellIconOverlayIdentifiers\  koopagit<i+1><Name>`
   (two leading spaces, as today) with default value = its CLSID string.
4. `SOFTWARE\Microsoft\Windows\CurrentVersion\Shell Extensions\Approved` with one value per CLSID
   (all ten): name = CLSID string, data = the name from step 1.

`unregister_keys` returns a `Tree` removal for every key of steps 1 (the `CLSID\{clsid}` key, which
holds `InprocServer32`), 2 and 3, and a `Value` removal for every value of step 4. It never removes
a shared parent key (`ContextMenuHandlers`, `ShellIconOverlayIdentifiers`, `Approved`).

### Part 6: self-registration exports (`com.rs`)

```rust
#[unsafe(no_mangle)] pub extern "system" fn DllRegisterServer() -> HRESULT;   // Scope::Machine
#[unsafe(no_mangle)] pub extern "system" fn DllUnregisterServer() -> HRESULT; // Scope::Machine
#[unsafe(no_mangle)] pub unsafe extern "system" fn DllInstall(install: BOOL, cmdline: PCWSTR) -> HRESULT;
```

- `DllInstall`: `cmdline` `user` (any case) means `Scope::User`. An empty or null `cmdline`, or
  `machine`, means `Scope::Machine`. Anything else returns `E_INVALIDARG`. `install` true registers,
  false unregisters. `regsvr32 /n /i:user koopagit_explorer.dll` registers for the current user;
  `regsvr32 /u /n /i:user koopagit_explorer.dll` removes it.
- All three run inside `guard_hresult`.
- **Register**: the DLL path is the module's full path (`GetModuleFileNameW` with a buffer that
  doubles until the path fits). Each `Key` is created with `RegCreateKeyExW` (`KEY_WRITE`) and each
  value written with `RegSetValueExW` as `REG_SZ`. On the first failure, the scope's removals run
  (errors ignored) and the failure is returned as `HRESULT::from_win32(code)`.
- **Unregister**: `Tree` uses `RegDeleteTreeW(root, path)`, which deletes the key and everything
  under it; `Value` uses `RegDeleteKeyValueW(root, path, name)`. `ERROR_FILE_NOT_FOUND`
  counts as success. The first other error is returned after every removal was tried.
- After a register or unregister that succeeds, `SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST,
  None, None)` tells Explorer.
- Overlays still need an Explorer restart; the installer already restarts it.

### Part 7: context menu changes (`com.rs`)

**Background path (goal 6).** `Initialize` gets the folder path with
`SHGetNameFromIDList(pidlfolder, SIGDN_FILESYSPATH)`, turns the returned `PWSTR` into a `PathBuf`
with `OsString::from_wide` (no lossy conversion), and frees it with `CoTaskMemFree`. A failure (a
library or another non-file-system folder) leaves `background` as `None`, as today.

**Menu entries.** `MenuState.actions: Vec<Action>` becomes `entries: Vec<MenuEntry>`:

```rust
struct MenuEntry { action: Action, verb: String, help: String }
```

`insert_nodes` pushes a `MenuEntry` where it pushed an `Action`, with the same roll-back rules.
`verb` is `strip_accelerators(label)` (top entries already start with `Git `). `help` is the node's
`help`, or `no description for this command is available` when it is empty.

**Duplicate guard (spec-shell §1.1 exit 11).** A `static MENU_MARKER: u8` exists; its address is
the marker. `insert_nodes` inserts with `InsertMenuItemW` and a `MENUITEMINFOW` that sets
`dwItemData` to the marker (`MIIM_DATA`) on every separator, item and popup it inserts.
`QueryContextMenu`, right after the `CMF_DEFAULTONLY` check, reads `MIIM_DATA` of every item of
`hmenu` with `GetMenuItemInfoW` (by position) and returns `S_OK` (no items) when one carries the
marker.

**Shortcut target (spec-shell §1.1 exit 10).** When `uflags` has `CMF_VERBSONLY` and exactly one
item is selected, `QueryContextMenu` resolves the target: for a path ending in `.lnk` (any case),
`CoCreateInstance(ShellLink)` → `IPersistFile::Load` → `IShellLinkW::GetPath` (buffer of 32 768
characters, flags 0); any other path is its own target. When resolving fails, or
`Repo::is_in_working_tree(target)` is false, it returns `S_OK` with no items.

**`GetCommandString` (goal 5).** `idcmd` is the offset into `entries`. An unknown offset returns
`E_INVALIDARG`, and so does a null `pszname` or `cchmax == 0`.

| `utype` | Copies | Into |
|---|---|---|
| `GCS_HELPTEXTW` (5) | `help` | UTF-16, at most `cchmax - 1` units, then NUL |
| `GCS_HELPTEXTA` (1) | `help` | UTF-8, at most `cchmax - 1` bytes cut at a character boundary, then NUL |
| `GCS_VERBW` (4) | `verb` | as `GCS_HELPTEXTW` |
| `GCS_VERBA` (0) | `verb` | as `GCS_HELPTEXTA` |
| anything else | nothing | returns `E_INVALIDARG` |

The truncating copy is a small platform-neutral helper with unit tests.

**`InvokeCommand` with a verb.** When `info.cbSize` is at least the size of
`CMINVOKECOMMANDINFOEX`, `fMask` has `CMIC_MASK_UNICODE` and the high word of `lpVerbW` is not 0,
the verb is `lpVerbW` (UTF-16). Otherwise, when the high word of `lpVerb` is not 0, the verb is
`lpVerb` read as UTF-8 (lossy). The entry whose `verb` equals it exactly is invoked. No match
returns `E_INVALIDARG`. A numeric `lpVerb` works as today.

### Part 8: installer (`install.ps1`)

- **Scope.** The extension is registered per user when `$script:Dest` is writable without admin
  rights (`Test-Writable`, which covers the "only for you" location `$UserDest`), and per machine
  otherwise (`$ProgramFilesDest`).
- **Elevation.** `$needAdmin` becomes `-not (Test-Writable $script:Dest)`. Registering no longer
  needs admin by itself. `Show-Plan` shows the "Admin" row only when `$needAdmin` is true.
- **Register** (in `Install-Files`, after copying): a helper `Invoke-Regsvr32([string[]]$Arguments)`
  runs `Start-Process regsvr32.exe -ArgumentList ... -Wait -PassThru -WindowStyle Hidden` and fails
  with `regsvr32 failed (exit code N)` when `ExitCode` is not 0 (`regsvr32` is a GUI program, so
  `Invoke-Native` would not wait for it). Machine: `/s "<dll>"`. User: `/s /n /i:user "<dll>"`. Then
  `Restart-Explorer`, as today. The `register.reg` text replacement is deleted.
- **Leftover machine registration.** When the extension is registered per user and
  `HKLM:\Software\Classes\CLSID\$MenuClsid` exists, the installer warns: "An earlier install
  registered the Explorer extension for all users; run this installer with -Uninstall as
  administrator to remove it." It does not remove it.
- **Uninstall.** `Uninstall-Files` is split by scope:
  - when `HKCU:\Software\Classes\CLSID\$MenuClsid` exists, the non-elevated process runs
    `regsvr32 /s /u /n /i:user "<dll>"` before any elevated step;
  - when `HKLM:\Software\Classes\CLSID\$MenuClsid` exists, the elevated step runs
    `regsvr32 /s /u "<dll>"`;
  - elevation is asked only when the machine registration exists or `$Dest` is not writable;
  - when the DLL file is missing, the uninstaller warns: "Cannot unregister the Explorer extension:
    <dll> is missing. Install KoopaGit again, then run -Uninstall." and goes on removing files.
  - `Restart-Explorer` runs after a successful unregister, as today.
- `Test-ExplorerRegistered` keeps checking `HKEY_CLASSES_ROOT`, which merges both scopes.
- The uninstall check `Fail 'run the uninstaller from a KoopaGit checkout (it needs unregister.reg)'`
  keeps its check (the elevated step runs `install.ps1` from the checkout) and drops the
  parenthesis.
- `crates/koopagit-explorer/register.reg` and `unregister.reg` are deleted.

### Documentation

- `crates/koopagit-explorer/README.md`: "Layout" says the icons come from `icons/` in the
  repository (`generate.py`). "Register" describes `regsvr32 koopagit_explorer.dll` (admin, all
  users), `regsvr32 /n /i:user koopagit_explorer.dll` (current user, no admin), `/u` to remove, then
  restart Explorer, and says the HKCU overlay keys are not confirmed to work. "Behaviour" gains
  bullets for the fallback chain, the help text and verbs, the duplicate guard and the classes; the
  "Not implemented yet" list drops `GetCommandString` help text. The "Status: unverified" note
  stays.
- `README.md` lines 260-290: the manual `reg import` steps become the `regsvr32` commands above.
- `docs/divergences.md`:
  - "Overlay mechanism" row: the handlers are registered by the DLL itself (`DllRegisterServer`,
    or `DllInstall` with `user`), not through TortoiseOverlays. The fallback chain is one step, as
    spec-shell §2.2.
  - "Overlay icon set" row: the icons are generated from the Nautilus emblem artwork by
    `crates/koopagit-explorer/icons/generate.py`.
  - New row "Per-user registration": TortoiseGit registers per machine through its MSI. KoopaGit's
    "only for you" install registers under HKCU, including
    `HKCU\...\ShellIconOverlayIdentifiers`, which Microsoft documents only under HKLM, so overlays
    may not show for a per-user install. Reason: the "only for you" install must not need admin
    rights.
  - New row "Context menu verbs and duplicate guard": KoopaGit removes every `&` from the verb (not
    only the first), accepts Unicode verbs (`lpVerbW`), and marks every inserted item, not only the
    folder submenu, so the menu is never added twice. Reason: with `Directory` and `Folder` both
    registered, every directory matches two classes.

### Tests

1. `koopagit-shell`, `overlay.rs` (every platform):
   - with `OverlaySet::ALL`, every row of the table maps as today (the existing `status_mapping`
     test passes unchanged);
   - each fallback row: Deleted → Modified, Modified → Normal, Added → Modified, Conflicted →
     Modified when the slot is missing from `loaded`;
   - Normal with skip-worktree and assume-valid: Locked; without Locked loaded: ReadOnly; without
     either: Normal;
   - Unversioned and Ignored with their slot missing still map to themselves (no fallback);
   - a file that is Added, with neither Added nor Modified loaded, gives Modified (one step only);
   - a folder that is Added counts as Modified first, so with Modified not loaded it gives Normal;
   - `OverlaySet` `contains` / `with` / `ALL` / `EMPTY`.
2. `koopagit-explorer`, `registry.rs` (every platform):
   - `clsid_string` of the menu CLSID is `{5e1a8f00-6b4c-4d1f-9a2e-7c0d3b1e4a00}`;
   - `register_keys(Machine, dll)` uses only `LocalMachine`, `User` only `CurrentUser`; class keys
     start with `Software\Classes\`;
   - every class in `MENU_CLASSES` has a `ContextMenuHandlers\koopagit` key whose default is the
     menu CLSID;
   - every `InprocServer32` key has the given `dll` and `ThreadingModel` = `Apartment`;
   - the nine overlay keys are `  koopagit1Conflict` … `  koopagit9Unversioned`, in that order;
   - `Approved` has ten values;
   - every key of `register_keys` is a `Tree` removal or lies under one, every `Approved` value has
     a `Value` removal, and no removal names a shared parent key.
3. `koopagit-explorer`, `tests/icons.rs` (every platform): for each `Overlay::ALL`, the file
   `icons/<Name>Icon.ico` exists, starts with an ICONDIR of type 1 and five entries of 16, 24, 32,
   48 and 256 px, 32 bits per pixel, and each entry's offset and size lie inside the file.
4. `koopagit-explorer`, `com.rs` `#[cfg(test)]` (the `windows-latest` job):
   - the truncating copy helpers (UTF-16 and UTF-8): short text, text that is cut, `cchmax` 1, and
     a multi-byte character at the cut;
   - `insert_nodes` fills `entries` with verbs without `&` and the default help for an empty one;
   - after `insert_nodes`, the marker check finds the marker in the menu, and an empty menu from
     `CreatePopupMenu` has none;
   - the existing `insert_nodes` and `guard` tests, adapted to `entries`.
5. `python3 crates/koopagit-explorer/icons/generate.py --check` exits 0 on the committed files
   (run by the build session; not in CI).

`DllRegisterServer` and `DllInstall` are not run in CI: they write to the real registry. They are
checked by review, by the Windows build, and by the to-do below.

## To-dos

- **Test the extension on a real Windows machine.** Who: the owner, or anyone they ask with a
  Windows 10 or 11 machine. When: after the merge. Steps: run `install.ps1` once with the "only for
  you" location and once with Program Files, with the Explorer extension registered. In a
  repository, check that the menu appears once on a file, a folder, a folder background, a drive
  and a `.lnk` file; that the status bar shows the help text; that overlays show for a modified,
  an added and a normal file; and, for the "only for you" install, whether overlays show at all
  (HKCU overlay keys). Then run `install.ps1 -Uninstall` and check that the menu and overlays are
  gone. What does not work until then: nobody knows whether Explorer loads the extension, so it
  stays marked experimental, and the per-user overlay row in `docs/divergences.md` stays
  unconfirmed.

## Decisions

### Decision 1: How does a per-user registration reach the DLL?

- **`DllInstall` with the command line `user`.** `regsvr32 /n /i:user` calls it, the standard
  pattern for per-user COM registration. `DllRegisterServer` stays the all-users registration.
- **`DllRegisterServer` picks the scope from elevation.** One entry point, but the same command does
  different things depending on how the prompt was started, which surprises people.
- **A `koopagit-proc` subcommand writes the keys.** Keeps the DLL small, but the issue asks for the
  DLL exports, and the key list would live outside the DLL it describes.

**Recommended:** `DllInstall` with `user`.
**Chosen:** `DllInstall` with `user`.
**Why:** it is explicit, `regsvr32` supports it, and machine registration keeps the standard
`DllRegisterServer`.

### Decision 2: Where are the overlay identifiers written for a per-user install?

- **Under HKCU, like every other key of that install.** No admin rights. Microsoft documents the
  key only under HKLM, so Explorer may ignore it; the to-do checks it and `docs/divergences.md`
  says so.
- **Under HKLM, with one UAC prompt for this step.** Overlays surely load, but the "only for you"
  install then needs admin rights, which the issue rules out.
- **Not at all for a per-user install.** Honest, but gives up overlays that may work.

**Recommended:** under HKCU.
**Chosen:** under HKCU.
**Why:** the issue requires no admin rights for the "only for you" install, and writing the keys
costs nothing when Explorer ignores them.

### Decision 3: Where does the fallback chain live?

- **In `koopagit-shell`'s `overlay_for`, driven by a `loaded` set in `OverlaySettings`.** Tested on
  every platform. Nautilus and Finder pass "all loaded" and see no change.
- **In the Explorer crate, after `overlay_for`.** The result of `overlay_for` has already dropped
  assume-valid when skip-worktree won, so the Locked → ReadOnly step cannot be computed there.

**Recommended:** in `koopagit-shell`.
**Chosen:** in `koopagit-shell`.
**Why:** it needs the status inputs that only `overlay_for` sees, and the issue asks for
platform-neutral tests.

### Decision 4: Does a fallback chain go more than one step?

- **One step, as the spec-shell §2.2 table.** Added falls back to Modified; when Modified is not
  loaded either, nothing shows.
- **Follow the chain until a loaded slot.** Shows something in more cases, but differs from
  TortoiseGit.

**Recommended:** one step.
**Chosen:** one step.
**Why:** TortoiseGit is the spec, and Modified (priority 1, early in the sorted key names) is almost
always loaded.

### Decision 5: How are the overlay icons made?

- **A standard-library Python script that draws the badges from shapes, reading the colours from
  the Nautilus SVGs, with the `.ico` files committed.** Same output on every machine, no new tool
  or crate, and the palette has one source.
- **Render the Nautilus SVGs with `rsvg-convert` or ImageMagick.** Exact same artwork, but the
  glyphs are SVG text, so the result depends on the installed fonts, and the tools are not on every
  machine.
- **A Rust generator with an SVG crate as a dev-dependency.** Adds a dependency tree to
  `Cargo.lock` for nine files that change rarely.

**Recommended:** the standard-library Python script.
**Chosen:** the standard-library Python script.
**Why:** it is reproducible and needs nothing new; the repository already ships Python for Nautilus.

### Decision 6: Which sizes does each icon hold?

- **16, 24, 32, 48 px as DIB, 256 px as PNG.** Covers small, medium, large and extra-large icon
  views without scaling up, at about 25 KB per file.
- **16, 32 and 48 px only.** Smaller, but extra-large views scale the 48 px badge up and blur it.

**Recommended:** 16, 24, 32, 48 and 256 px.
**Chosen:** 16, 24, 32, 48 and 256 px.
**Why:** Explorer scales overlays to the item's icon size, and the 256 px PNG entry is small.

### Decision 7: How is the menu kept from being added twice?

- **Mark every inserted item with a marker in `dwItemData` and return early when the menu already
  has one.** Works whatever we inserted (top entries only, or a submenu).
- **Mark only the folder-background submenu, as upstream.** Misses a file or folder menu that has
  only top entries, which `Folder` + `Directory` and `*` + `lnkfile` can now both match.

**Recommended:** mark every inserted item.
**Chosen:** mark every inserted item.
**Why:** the new classes make two matches common, and the cost is one `MENUITEMINFOW` field.

### Decision 8: What is an entry's verb?

- **The label with every `&` removed (`strip_accelerators`).** The same text upstream uses (top
  entries start with `Git `), without its first-`&`-only quirk.
- **The launcher command name (`commit`, `log`).** Stable, but several entries share a command
  with different arguments, and upstream does not use it.

**Recommended:** the label without accelerators.
**Chosen:** the label without accelerators.
**Why:** it matches upstream's verbs, and labels are unique within a menu.

### Decision 9: Which scope does `install.ps1` register?

- **Per user when the install folder is writable without admin rights, per machine otherwise.** The
  "only for you" location never asks for admin rights; Program Files registers for every user,
  like its files.
- **Ask the person.** More control, but one more question for a choice the folder already implies.

**Recommended:** follow the folder.
**Chosen:** follow the folder.
**Why:** the issue ties per-user registration to the "only for you" location.

### Decision 10: Does the build take spec-shell §1.1 exit 10 (shortcut target outside a repository)?

- **Yes, resolving `.lnk` targets with `IShellLinkW`.** With `lnkfile` registered, a shortcut's
  verbs-only menu (Start menu, desktop) would otherwise show KoopaGit entries for targets outside
  any repository.
- **No.** Less code, but the new `lnkfile` registration would show menus TortoiseGit hides.

**Recommended:** yes.
**Chosen:** yes.
**Why:** the exit exists upstream for exactly the class this item adds.
