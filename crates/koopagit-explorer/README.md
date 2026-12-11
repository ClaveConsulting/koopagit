# KoopaGit Explorer extension (Windows)

In-process COM server providing a context menu modelled on TortoiseGit's
classic Explorer menu (`IShellExtInit` + `IContextMenu`) and status overlays
(one `IShellIconOverlayIdentifier` class per overlay slot). On macOS/Linux this
crate compiles to an empty library so the workspace stays buildable.

**Status: unverified.** It type-checks and passes clippy for
`x86_64-pc-windows-msvc` (`cargo clippy --target x86_64-pc-windows-msvc -p
koopagit-explorer`), but it has not been built into a DLL, registered or loaded
into Explorer yet.

## Layout next to the DLL

```
koopagit_explorer.dll
koopagit-proc.exe        launched for every menu action
koopagit-merge.exe       "Review/apply single patch" (when available)
koopagit-askpass.exe     credential prompt git and ssh run (next to koopagit-proc.exe)
icons\<Name>Icon.ico     Conflict, Modified, Deleted, ReadOnly, Locked, Added, Normal, Ignored, Unversioned
```

The icons come from `icons/` in the repository. `icons/generate.py` (Python 3
standard library only) draws them from the Nautilus emblems' colours and
writes them; `python3 icons/generate.py --check` exits 1 when a committed
file differs from what it makes. `install.ps1` copies them next to the DLL.

## Register

The DLL writes and removes its own keys, with the path it was loaded from:

- `regsvr32 koopagit_explorer.dll` registers it for every user (HKLM, as
  administrator); `regsvr32 /u koopagit_explorer.dll` removes it.
- `regsvr32 /n /i:user koopagit_explorer.dll` registers it for the current
  user only (HKCU, no administrator rights);
  `regsvr32 /u /n /i:user koopagit_explorer.dll` removes it.

Restart Explorer afterwards (`install.ps1` does both). `install.ps1` registers
per user when the install folder is under `%LOCALAPPDATA%` or
`%USERPROFILE%`, or is writable and the installer does not run as
administrator; it registers per machine otherwise, so an administrator's
install into Program Files is for every user. The keys are listed in
`src/registry.rs`: the ten COM classes, the context menu for `*`, `Directory`,
`Directory\Background`, `Drive`, `Folder`, `lnkfile`, `InternetShortcut`,
`LibraryFolder` and `LibraryFolder\background`, the nine overlay identifiers
and the `Shell Extensions\Approved` values. Overlay identifiers under HKCU are
not confirmed to work: Microsoft documents them only under HKLM. The CLSIDs
are KoopaGit's own (`{5e1a8f0X-...}`), so it can coexist with TortoiseGit.

## Behaviour

- Menus come from `koopagit_shell::actions::query_menu` (same table, masks and
  early exits as the other platforms); items are inserted as `sep, top
  entries, TortoiseGit popup, sep`, with `&` accelerators kept.
- Multiple selected paths are passed to `koopagit-proc` through a UTF-16LE
  `/pathfile:` like upstream.
- Overlays share a one-entry status cache, like TortoiseGit's
  `g_filepath`/`g_filestatus`. The entry expires after one second, so a changed
  file shows its new overlay after F5. The overlay settings are re-read at most
  every two seconds. Status is computed in-process (no TGitCache equivalent
  yet; see `docs/divergences.md`), with no lock held while it runs.
- A panic in any COM method or DLL export returns `E_UNEXPECTED` (`DllMain`
  fails the load) instead of unwinding into Explorer. Programs started from
  the menu get `CREATE_NO_WINDOW`, so no console window opens.
- `GetCommandString` gives each entry's help text for the status bar
  (`GCS_HELPTEXTA`/`W`, "no description for this command is available" when
  an entry has none) and its verb (`GCS_VERBA`/`W`): the label without `&`.
  `InvokeCommand` accepts that verb, as ANSI `lpVerb` or Unicode `lpVerbW`.
- Every inserted separator, item and popup carries a marker in `dwItemData`.
  When the menu already holds one (a folder matches both `Directory` and
  `Folder`), the menu is not added again.
- A shortcut's verbs-only menu (`CMF_VERBSONLY`, one `.lnk`) shows entries
  only when the shortcut's target is inside a working tree.
- The folder-background path has no 260-character limit.
- When Explorer did not load an overlay handler (it loads only 15 in all),
  that slot falls back one step as upstream: Added, Deleted and Conflict show
  Modified, and Modified shows Normal. A skip-worktree file whose Locked slot
  is not loaded shows ReadOnly when it is also assume-valid and ReadOnly is
  loaded, and Normal otherwise. A handler counts as loaded once Explorer
  called its `GetOverlayInfo`.
- Not implemented yet: Windows 11 `IExplorerCommand` menu, right-drag menu,
  menu icons.
