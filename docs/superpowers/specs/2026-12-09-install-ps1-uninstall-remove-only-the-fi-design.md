# install.ps1 -Uninstall: remove only the files the installer wrote

Issue: #45

## Goal

`install.ps1 -Uninstall` must never delete a file that is not KoopaGit's. Today
`Uninstall-Files` (install.ps1:408-423) runs `Remove-Item -Recurse -Force $dest`, elevated.
The installer copies its files straight into the folder the user chose, with no `KoopaGit`
subfolder. So `-Dest C:\Tools` followed by `-Uninstall -Dest C:\Tools` deletes all of
`C:\Tools`.

After this change, uninstall deletes a fixed list of KoopaGit's own file names from the
install folder. It then deletes the folder itself only when nothing is left in it. With the
default folder (`%ProgramFiles%\KoopaGit` or `%LOCALAPPDATA%\Programs\KoopaGit`) that the
user has not added files to, the result is the same as today: the folder is gone.

The registry step (unregister the Explorer extension, restart Explorer), the PATH step and
the settings question are unchanged. The install flow is unchanged, except for one cleanup
line that has the same defect (Decision 4).

## What KoopaGit owns in the install folder

One new function, `Get-KoopaGitFiles($dest)`, returns the full paths of the KoopaGit files
that exist in `$dest`. It is the only place that knows these names:

1. Each name in `$Binaries`: `koopagit-proc.exe`, `koopagit-merge.exe`,
   `koopagit_explorer.dll`.
2. `koopagit.cmd`, which `Install-Files` writes.
3. The renamed leftovers that `Copy-Replacing` makes when a file is locked:
   `<binary>.old-<ticks>` for each name in `$Binaries`. These are matched with
   `Get-ChildItem -LiteralPath $dest -Filter "$name.old-*" -File`, one call per binary.
4. The overlay icons the Explorer extension loads: `icons\<Name>Icon.ico` for the nine names
   in `Overlay::icon_name` (`crates/koopagit-shell/src/overlay.rs`): `Conflict`, `Modified`,
   `Deleted`, `ReadOnly`, `Locked`, `Added`, `Normal`, `Ignored`, `Unversioned`. The installer
   does not write these today. A person may place them there by hand, as the README says.

The write probe `.koopagit-write-test` is not in the list. `Test-Writable` deletes it at
once, and it is not part of an install.

The list of nine icon names is copied into install.ps1 as a constant, `$OverlayIcons`, beside
`$Binaries`. A comment names `Overlay::icon_name` as the source, so a change there is
mirrored here.

## Uninstall-Files, after the change

`Uninstall-Files($srcRoot, $dest)` keeps its first block (unregister and restart Explorer) as
it is. The folder block becomes:

1. If `$dest` does not exist, do nothing more.
2. For each path from `Get-KoopaGitFiles $dest`, run `Remove-Item -LiteralPath $p -Force`
   (never `-Recurse`). When the removal of a file in `$dest` whose name starts with one of
   `$Binaries` fails, rename it to `<its name>.old-<ticks>` in the same folder, like
   `Copy-Replacing` does, and add the new path to a list of files that are still there. When
   the rename fails, or the file is `koopagit.cmd` or an icon, add its path to that list
   unchanged. Go on with the next file. A renamed binary still matches item 3 of the list
   above, so a later run finds it.
3. If `$dest\icons` exists and `Get-ChildItem -LiteralPath $dest\icons -Force` returns
   nothing, remove that folder with `Remove-Item -LiteralPath` (no `-Recurse`).
4. If `$dest` now has no entries (`Get-ChildItem -LiteralPath $dest -Force` returns nothing),
   remove it with `Remove-Item -LiteralPath` (no `-Recurse`) and print `Ok "Removed $dest"`.
5. If `$dest` still has entries and the list from step 2 is empty, print
   `Ok "Removed KoopaGit's files from $dest"`, then
   `Info "Kept the folder: it holds other files."`.
6. If the list from step 2 is not empty, print
   `Warn "Could not remove some of KoopaGit's files (Explorer may still have the DLL loaded):"`,
   then one `Info` line per file. End with
   `Info 'Restart Explorer or sign out, then run the uninstaller again.'`.
   A second run finds the `.old-` names through item 3 of the list above and removes them.

No step deletes a path that is not from `Get-KoopaGitFiles`, apart from the empty `icons`
folder and the empty install folder. Every `Remove-Item` uses `-LiteralPath`, so a folder
name with `[` or `]` is not read as a wildcard.

The elevated process prints these lines, and `Invoke-Elevated` copies them back as today.
Its lines start with spaces and a glyph, which the existing filter (`'^\s+\S '`) keeps.

## Invoke-Uninstall, after the change

- The "not installed" check at install.ps1:797 becomes: no KoopaGit file in `$script:Dest`
  (`Get-KoopaGitFiles` returns nothing) and the Explorer extension is not registered. Today
  it checks only that the folder exists, so `-Uninstall -Dest C:\Tools` with no KoopaGit
  files in it would go on to the confirmation.
- The confirmation line at install.ps1:801 changes from `Info "$script:Dest"` to
  `Info "KoopaGit's files in $script:Dest"`. The person sees that only those files go.
- The label of the elevated step at install.ps1:442 changes from `"Removing $script:Dest"` to
  `"Removing KoopaGit from $script:Dest"`.
- Everything else in `Invoke-Uninstall` stays as it is: the checkout check, the settings
  question, `Remove-UserPath`, and the final screen.

## Install cleanup

`Install-Files` line 389 runs `Get-ChildItem $dest -Filter '*.old-*' | Remove-Item`. In a
shared folder that deletes any other program's `*.old-*` file. It changes to remove only the
`<binary>.old-*` files, using the same per-binary match as item 3 of the list above. Nothing
else in `Install-Files` changes.

## Test

A new integration test, `crates/koopagit-explorer/tests/install_uninstall.rs`, starts with
`#![cfg(windows)]`, so it runs only on Windows. CI runs `cargo test --workspace` on
`windows-latest`, so it runs there. It uses `tempfile` as a dev-dependency of
`koopagit-explorer` (`tempfile.workspace = true`).

It runs the script's elevated step directly. That path calls `Uninstall-Files` with no admin
check and no prompts:

```
powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <repo>\install.ps1
    -ElevatedStep uninstall -Source <repo> -Dest <temp folder>
```

`<repo>` is `CARGO_MANIFEST_DIR` joined with `..\..`. The test asserts the exit code is 0.

Before it runs the script, the test checks whether the Explorer extension is registered
(`reg query "HKCR\CLSID\{5e1a8f00-6b4c-4d1f-9a2e-7c0d3b1e4a00}\InprocServer32"` succeeds).
If it is, the test prints why and returns without running the script. Otherwise the script
would unregister the developer's extension and restart Explorer.

Cases, each in its own temporary folder:

1. **Shared folder.** The folder holds the three binaries (empty files), `koopagit.cmd`,
   `koopagit_explorer.dll.old-123`, `icons\NormalIcon.ico`, and also `other.exe`,
   `notes.old-1`, `icons\other.ico` and `sub\keep.txt`. After the run, only `other.exe`,
   `notes.old-1`, `icons\other.ico` and `sub\keep.txt` exist, and the folder exists.
2. **KoopaGit-only folder.** The folder holds the three binaries, `koopagit.cmd` and
   `icons\ModifiedIcon.ico`. After the run, the folder does not exist.
3. **Missing folder.** `-Dest` names a folder that does not exist. The exit code is 0 and
   nothing is created.

The install cleanup change (Decision 4) has no automated test: `Install-Files` needs a built
release tree. The pull request describes a manual check on Windows: install with
`-Dest C:\Tools` into a folder that holds an unrelated `x.old-1`, confirm it stays, then
uninstall and confirm every unrelated file stays.

## To-dos

None.

## Decisions

### Decision 1: How does uninstall know which files are KoopaGit's?

- **A fixed list of names in the script.** The binaries, `koopagit.cmd`, their `.old-`
  leftovers and the nine overlay icons. Works for installs made before this change.
- **A manifest file written at install time.** Exact for new installs, but installs made
  before this change have no manifest, and a lost manifest leaves files behind.
- **Install into a `KoopaGit` subfolder of `-Dest`.** Uninstall could then delete the
  subfolder. It changes install behaviour and moves existing installs, which the issue rules
  out.

**Recommended:** a fixed list of names in the script.
**Chosen:** a fixed list of names in the script.
**Why:** the installer writes a short, known set of names, and the list also covers every
install made before this change.

### Decision 2: What happens to the `icons` folder?

- **Remove only the nine `<Name>Icon.ico` files, then the folder if it is empty.**
- **Remove the whole `icons` folder.** Simple, but in a shared folder `icons` may belong to
  another program.
- **Leave it alone.** The installer does not write it today.

**Recommended:** remove only the nine icon files, then the folder if it is empty.
**Chosen:** remove only the nine icon files, then the folder if it is empty.
**Why:** the issue names the `icons` folder as KoopaGit's, but `C:\Tools\icons` is a likely
name for another program's folder. Removing only KoopaGit's file names is safe either way.

### Decision 3: What happens when a file cannot be removed?

- **Rename it to `.old-<ticks>`, keep going, list what is left, and ask for a second run.**
- **Stop at the first failure.** Leaves a half-removed install with no clear next step.

**Recommended:** rename, keep going, list what is left.
**Chosen:** rename, keep going, list what is left.
**Why:** a DLL that Explorer has loaded can be renamed but not deleted, as `Copy-Replacing`
already relies on. A second run of the uninstaller finds the `.old-` names and removes them.

### Decision 4: Does install's `*.old-*` cleanup change too?

- **Narrow it to `<binary>.old-*`.** The same per-binary match uninstall uses.
- **Leave it as it is.** The issue says install behaviour is unchanged.

**Recommended:** narrow it to `<binary>.old-*`.
**Chosen:** narrow it to `<binary>.old-*`.
**Why:** the issue's goal is that the script cannot delete files that are not KoopaGit's.
Install's cleanup deletes another program's `*.old-*` files in a shared folder, which is the
same defect. For KoopaGit's own files the behaviour is unchanged.

### Decision 5: How is the change tested?

- **A Windows-only Rust integration test that runs the script's elevated uninstall step.**
  Runs in CI on `windows-latest` with no new tools.
- **A Pester test.** Needs a Pester version on the machine and a separate CI step.
- **A manual check in the pull request only.**

**Recommended:** a Windows-only Rust integration test.
**Chosen:** a Windows-only Rust integration test.
**Why:** `-ElevatedStep uninstall` already calls `Uninstall-Files` directly with no prompts,
so `cargo test` can drive it. The issue asks for a Pester-free self-check if one fits, and
this one fits.
