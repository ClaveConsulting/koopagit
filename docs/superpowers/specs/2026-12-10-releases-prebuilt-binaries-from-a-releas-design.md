# Releases: prebuilt binaries from a release workflow, and a proper Windows install

Issue: #75

## Goal

A person can install KoopaGit without compiling it:

1. A GitHub Actions release workflow, started by a version tag, builds `--release --locked` for
   Windows x64, macOS arm64, macOS x86_64 and Linux x86_64. It attaches one archive per platform
   and a `SHA256SUMS` file to a GitHub release. The release notes come from `CHANGELOG.md`.
2. `install.sh` and `install.ps1` download the matching archive by default. They build from source,
   as today, when the script runs from a source checkout, when the person asks for it, when there
   is no release yet, or when no archive fits the machine. Rust, the C/C++ build tools and the
   source checkout are only installed for a build from source.
3. Windows: the installer writes an Add/Remove Programs entry whose uninstall command needs no
   source checkout, and two Start Menu shortcuts: **Settings** and **About KoopaGit**.
4. Windows: `koopagit-proc.exe`, `koopagit-merge.exe` and `koopagit-askpass.exe` carry the KoopaGit
   icon and a version resource; `koopagit_explorer.dll` carries a version resource. The bundle
   versions in both macOS `Info.plist` files come from the workspace version.
5. `koopagit update` (#67) updates a prebuilt installation from the latest release.
6. `README.md`'s Install section and its Status note describe the new flow.
7. CI builds and packages the release configuration for Linux and Windows on every pull request.

The work builds on #45 (install.ps1 removes only its own files) and #67 (`koopagit update` and the
installers' `--update` / `-Update`), which have both landed.

Out of scope: code signing and notarisation (a separate item), and MSI, deb, rpm, Flatpak,
Homebrew and winget packages. The section "What the archives make easy later" says which of those
the archives prepare. Windows on ARM64 and Linux on ARM64 get no archive; they keep building from
source.

## What TortoiseGit does

TortoiseGit ships an MSI per architecture from its download page. The MSI registers TortoiseGit in
Add/Remove Programs and adds Start Menu entries, and its programs carry the TortoiseGit icon and a
version resource. KoopaGit has no MSI (out of scope). `install.ps1` writes the same kind of
Add/Remove Programs entry and Start Menu folder itself, with "KoopaGit" wherever TortoiseGit shows
its own name. This is recorded in `docs/divergences.md` (see Documentation).

## Build order

The parts below can land as one branch in this order, each one verified before the next:
Part 1 (resources and versions), Part 2 (archives and the packaging script), Part 6 (CI),
Part 5 (release workflow), Part 3 (installers), Part 4 (`koopagit update`), then the documentation.

## The version

- The one version is `[workspace.package] version` in `Cargo.toml` (today `0.1.0`). It follows
  Semantic Versioning. A version with a `-` (for example `0.2.0-rc.1`) is a pre-release.
- A release tag is `v<version>`, for example `v0.1.0`.
- Scripts read the version with one `sed` expression over `Cargo.toml`, the first `version = "..."`
  line after `[workspace.package]`. The expression lives in one place,
  `scripts/workspace-version.sh`, which prints the version. `integrations/macos/build.sh` and
  `scripts/package-release.sh` call it.
- The numeric version is the part before any `-`, for example `0.2.0` for `0.2.0-rc.1`. Places
  that only accept digits use it (the macOS bundle versions and the Windows `FILEVERSION`).

## Part 1: what the programs carry

### Windows resources

- A new file, `assets/windows/koopagit.rc`, holds a `VERSIONINFO` block and an optional icon:
  - `FILEVERSION` and `PRODUCTVERSION`: the numeric version as four numbers (`0,1,0,0`).
  - String values: `CompanyName` `KoopaGit`, `ProductName` `KoopaGit`, `FileVersion` and
    `ProductVersion` the full version (`0.2.0-rc.1`), `FileDescription` and `OriginalFilename`
    per program (below), `LegalCopyright` `GPL-3.0-or-later`.
  - `1 ICON "KoopaGit.ico"` only when the macro `KOOPAGIT_ICON` is defined. Icon ID 1 is the one
    Explorer, the taskbar and the Add/Remove Programs entry show.
  - No application manifest. The Rust linker's default manifest stays, so the programs' DPI and
    code-page behaviour does not change (Decision 10).
- A new file, `assets/windows/KoopaGit.ico`, holds the logo at 16, 24, 32, 48 and 256 px, each as
  a PNG image inside the ICO. `assets/logo/render.sh` gains the step that writes it. A new script,
  `assets/logo/ico.py` (Python standard library only, like
  `crates/koopagit-explorer/icons/generate.py`), packs the PNGs into the ICO. When Inkscape is not
  available on the machine that runs the build, the PNGs come from `integrations/macos/Host/AppIcon.icns`
  (`iconutil -c iconset`), scaled to 24 and 48 px with `sips`. The `.ico` is committed.
- A new `build.rs` in `koopagit-proc`, `koopagit-merge`, `koopagit-askpass` and
  `koopagit-explorer`. Each one does nothing unless `CARGO_CFG_TARGET_OS` is `windows`. On Windows
  it compiles `assets/windows/koopagit.rc` with the `embed-resource` crate (a new
  build-dependency of these four crates, added to `[workspace.dependencies]`). It passes the
  version macros, the program's `FileDescription` and `OriginalFilename`, and `KOOPAGIT_ICON` for
  the three programs. It links the resource into the crate's program or DLL only, not into its
  tests.

| Crate | `OriginalFilename` | `FileDescription` | Icon |
|---|---|---|---|
| `koopagit-proc` | `koopagit-proc.exe` | `KoopaGit` | yes |
| `koopagit-merge` | `koopagit-merge.exe` | `KoopaGitMerge` | yes |
| `koopagit-askpass` | `koopagit-askpass.exe` | `KoopaGit SshAskPass` | yes |
| `koopagit-explorer` | `koopagit_explorer.dll` | `KoopaGit shell extension` | no |

The `.rc` file is compiled by `rc.exe`, which comes with the Visual Studio Build Tools' Windows
SDK. The installer already installs those for a build from source.

### macOS bundle versions

- `integrations/macos/Host/Info.plist` and `integrations/macos/FinderSync/Info.plist` keep the keys
  `CFBundleShortVersionString` and `CFBundleVersion`, with the value `0.0.0` and an XML comment:
  "build.sh writes the workspace version here."
- `integrations/macos/build.sh` sets both keys in the copied `Info.plist` files to the numeric
  version with `plutil -replace`, before it signs. macOS accepts only digits and dots there.

### The prebuilt marker

The release workflow builds with the environment variable `KOOPAGIT_PREBUILT=1`. `koopagit-proc`
reads it at compile time with `option_env!("KOOPAGIT_PREBUILT")` in `update.rs`. Cargo rebuilds
the crate when that variable changes. A build without it is a build from source. Nothing else
reads the marker (Decision 11).

## Part 2: the archives

### Names

Each release has these assets (Decision 2):

| Platform | Asset | Built on |
|---|---|---|
| Windows x64 | `koopagit-<version>-windows-x64.zip` | `windows-latest`, target `x86_64-pc-windows-msvc` |
| macOS arm64 | `koopagit-<version>-macos-arm64.tar.gz` | `macos-latest`, target `aarch64-apple-darwin` |
| macOS x86_64 | `koopagit-<version>-macos-x86_64.tar.gz` | `macos-latest`, target `x86_64-apple-darwin` (Decision 3) |
| Linux x86_64 | `koopagit-<version>-linux-x86_64.tar.gz` | `ubuntu-22.04`, target `x86_64-unknown-linux-gnu` (Decision 4) |
| All | `SHA256SUMS` | the lines of `sha256sum` for the four archives |

The platform part of each name is what the platform's own tools call it: "x64" on Windows, and
`uname -m` on macOS and Linux.

### Contents

Each archive holds one top folder, `koopagit-<version>-<platform>/`, so extracting it never spills
files into the current folder. In it:

- Every platform: `VERSION` (the version and a newline), `LICENSE`, `README.md`, and the platform's
  installer (`install.sh`, or `install.ps1` on Windows).
- `windows-x64`: `koopagit-proc.exe`, `koopagit-merge.exe`, `koopagit-askpass.exe`,
  `koopagit_explorer.dll`, and `icons\<Name>Icon.ico` for the nine overlay icons.
- `macos-arm64` and `macos-x86_64`: `KoopaGit.app`, built and ad-hoc signed by
  `integrations/macos/build.sh`, and `integrations/macos/install.sh`.
- `linux-x86_64`: `bin/koopagit-shell`, `bin/koopagit-proc`, `bin/koopagit-merge`,
  `bin/koopagit-askpass`, and `integrations/nautilus/` with `install.sh`, `koopagit_nautilus.py`
  and `emblems/*.svg`.

An extracted archive is an installer folder: running its `install.sh` / `install.ps1` installs the
programs next to it, without a download (Part 3).

### `scripts/package-release.sh`

A new POSIX shell script that builds and packages one platform:
`scripts/package-release.sh <platform> [<output folder>]` (default output: `target/dist`). The
workflow and the CI job call it, and a person can run it locally. It:

1. Reads the version with `scripts/workspace-version.sh`.
2. Builds with `cargo build --release --locked --target <triple>` and the platform's packages:
   `koopagit-shell koopagit-proc koopagit-merge koopagit-askpass`, plus `koopagit-explorer` on
   Windows. On macOS it runs `integrations/macos/build.sh` with `KOOPAGIT_TARGET=<triple>` instead.
3. Copies the files listed above into `<output>/koopagit-<version>-<platform>/`.
4. Checks the result:
   - Every file of the list is present.
   - Linux: `readelf -d` on each program lists no shared library outside `libc.so.6`, `libm.so.6`,
     `libgcc_s.so.1`, `libpthread.so.0`, `libdl.so.2`, `librt.so.1`, `ld-linux-x86-64.so.2` and
     `libfontconfig.so.1`. A new dependency fails the script, so the installer's list of runtime
     packages (Part 3) is updated with it.
   - Windows: `koopagit-proc.exe`'s version resource has `ProductName` `KoopaGit` and
     `ProductVersion` equal to the version (read with PowerShell's `(Get-Item ...).VersionInfo`).
   - macOS: `codesign --verify --deep --strict` passes on `KoopaGit.app`, and
     `CFBundleShortVersionString` equals the numeric version.
5. Writes the archive: `tar -czf` on macOS and Linux, and on Windows
   `powershell -NoProfile -Command Compress-Archive`. The script runs under Git Bash on the
   Windows runner.

The packages are not stripped by hand. The release profile already leaves out debug information
for dependencies.

`integrations/macos/build.sh` gains `KOOPAGIT_TARGET` (a Rust target triple, optional). When it is
set, cargo gets `--target`, the binaries come from `target/<triple>/release`, and `swiftc` gets
`arm64-apple-macos12.0` or `x86_64-apple-macos12.0` from the triple. Without it, the build stays as
today (the machine's own architecture). `build.sh` also gains `--locked`.

`scripts/release-notes.sh <version>` prints the `## [<version>]` section of `CHANGELOG.md`
without its heading, up to the next `## ` heading. It exits 1 when the section is missing or empty.

### What the archives make easy later

- **winget**: the Windows zip has a fixed layout and a fixed URL per version. A winget manifest
  can point at it, but winget's portable-zip type cannot register the Explorer extension or write
  the Start Menu entries. A winget package needs an installer type. The Add/Remove Programs values
  in Part 3 are the ones that installer must write.
- **MSI**: the zip's file list maps one to one onto a WiX file list, and Part 3's registry values
  are the MSI's `ARP*` properties.
- **Homebrew**: a cask can install `KoopaGit.app` from the macOS archives directly. Homebrew asks
  for signed and notarised apps, so it waits for the signing item.
- **deb and rpm**: the Linux archive's `bin/` and `integrations/nautilus/` map onto `/usr/bin` and
  the system nautilus-python folder. The runtime package list in Part 3 is the package's
  dependency list.
- **Flatpak**: not made easier. A Flatpak cannot load a Nautilus extension into the host's
  Nautilus.

## Part 3: the installers

### How the installer picks the install method

Both installers decide first, before the wizard's first screen, in this order (Decision 5):

1. **An extracted archive.** The script's own folder holds `VERSION` and the platform's programs
   (`KoopaGit.app`, `bin/koopagit-proc` or `koopagit-proc.exe`). It installs those programs, and
   downloads nothing. This is also what a person gets who downloads an archive by hand, extracts it
   and runs its installer.
2. **From source, when asked.** `--from-source` (`install.sh`) or `-FromSource` (`install.ps1`).
3. **From source, from a checkout.** The script runs from a checkout, or the current folder is
   one (today's `is_checkout` / `Test-Checkout` rule). A clone is built, as today.
4. **Prebuilt.** The machine has an archive (below), and a release exists. The installer downloads
   the archive, checks it, extracts it into a temporary folder, and runs the extracted installer
   with the same arguments (Decision 6). It waits for it, removes the temporary folder, and exits
   with its exit status.
5. **From source, as a fallback.** Otherwise. The installer prints one line that says why, for
   example `No prebuilt KoopaGit for Linux aarch64; building from source.` or
   `No KoopaGit release is published yet; building from source.` Then it goes on as today: it
   clones the source into `KOOPAGIT_SRC`.

`--check` / `-Check` and `--uninstall` / `-Uninstall` never download. `--check` prints which
method an install would use, as its first line after the header: `Install method: prebuilt
KoopaGit <version> (<platform>)`, `Install method: build from source (<reason>)`, or
`Install method: this archive (KoopaGit <version>)`. For the prebuilt method it reads the latest
version (one request) and nothing more. The rest of `--check` checks that method's prerequisites.

**Which machines have an archive:**

| Platform | Archive | Test |
|---|---|---|
| macOS 12+ on Apple silicon | `macos-arm64` | `sysctl -n hw.optional.arm64` prints `1` (true under Rosetta too) |
| macOS 12+ on Intel | `macos-x86_64` | otherwise |
| Linux x86_64 with glibc 2.35 or newer | `linux-x86_64` | `uname -m` is `x86_64`, and `getconf GNU_LIBC_VERSION` prints `glibc` 2.35 or newer (it fails on musl) |
| Windows 10/11 x64 | `windows-x64` | `$Arch` is `AMD64` |

Windows on ARM64 builds from source: Explorer is an ARM64 process there and cannot load an x64
shell extension. The fallback line says so.

**Finding the release:**

- The version is the environment variable `KOOPAGIT_VERSION` when it is set and not empty (to pin
  or roll back), else the latest release.
- The latest release is read from the `Location` header of
  `https://github.com/ClaveConsulting/koopagit/releases/latest`, without following the redirect.
  A header that ends in `/releases/tag/v<version>` gives the version. Any other answer (GitHub
  sends `/releases` when there is no release) means no release.
  - `install.sh`: `curl -fsSI` and the `location:` line, case-insensitive, its carriage return
    removed.
  - `install.ps1`: `[Net.HttpWebRequest]` with `AllowAutoRedirect = $false` and method `HEAD`. It
    works in Windows PowerShell 5.1 and in PowerShell 7.
- The archive is
  `https://github.com/ClaveConsulting/koopagit/releases/download/v<version>/koopagit-<version>-<platform>.<ext>`,
  and `SHA256SUMS` sits beside it.
- Pre-releases are never "latest" on GitHub, so only `KOOPAGIT_VERSION` installs one.

**Checking and extracting:**

- The installer downloads both files into a new temporary folder (`mktemp -d`;
  `%TEMP%\koopagit-download-<PID>` on Windows), and prints
  `Downloading KoopaGit <version> for <platform>...`.
- It computes the archive's SHA-256 (`shasum -a 256` on macOS, `sha256sum` on Linux,
  `Get-FileHash` on Windows) and compares it with the archive's line in `SHA256SUMS`. A missing line
  or another hash stops the installer with
  `error: the download of <archive> does not match its checksum in SHA256SUMS`, and nothing is
  installed (Decision 14).
- A failed download also stops the installer, with
  `error: cannot download <url>. Run the installer with --from-source to build KoopaGit instead.`
  (`-FromSource` on Windows). There is no silent fallback to a build after a failed download.
- `tar -xzf` or `Expand-Archive` extracts the archive into the same temporary folder.
- `install.sh` needs `curl` for this step. When it is missing, it stops with
  `error: curl is needed to download KoopaGit; install curl, or run with --from-source`.

### What a prebuilt install needs

The wizard keeps its screens. In prebuilt mode (an extracted archive), the steps are **Check →
Setup → Prepare → Install → Finish**: there is no Build step. The memory check and its
`CARGO_BUILD_JOBS` cap run only for a build from source.

| | macOS | Linux | Windows |
|---|---|---|---|
| Checked and installed when missing | git (from the Xcode command-line tools when there is no other git) | git; the runtime libraries (below); nautilus-python when Nautilus is present | Git for Windows (winget) |
| Not needed | Rust, the Swift compiler, the source checkout | Rust, a C compiler, pkg-config, the fontconfig headers, the source checkout | Rust, the Visual Studio Build Tools, the source checkout |

On Linux the runtime libraries are today's GUI libraries plus `libfontconfig.so.1`. The packages
per package manager, in a new function `linux_runtime_packages` beside `linux_packages`:

- apt: `git libfontconfig1` and today's `gui_packages`, plus `python3-nautilus` when Nautilus is
  present.
- dnf: `git fontconfig` and today's `gui_packages`, plus `nautilus-python`.
- pacman: `git fontconfig` and today's `gui_packages`, plus `python-nautilus`.

`--check` in prebuilt mode reports these prerequisites and no build tools.

### macOS, prebuilt

- The install step runs the archive's `integrations/macos/install.sh <apps-dir>` with
  `KOOPAGIT_PREBUILT_APP=<archive>/KoopaGit.app`. With that variable set,
  `integrations/macos/install.sh` does not run `build.sh`. It replaces `<apps-dir>/KoopaGit.app`
  with a copy made by `ditto`, which keeps the signature. Everything after that is as today: the
  old registrations are dropped, the extension is registered and enabled, Finder restarts, and the
  `koopagit` command is written.
- After the copy, it runs `xattr -dr com.apple.quarantine <apps-dir>/KoopaGit.app` and ignores a
  failure. A `curl` download carries no quarantine flag, but an archive downloaded in a browser
  does, and macOS refuses to open an ad-hoc signed app that carries it (Decision 15).
- The install location, the command location and the PATH questions are today's.

### Linux, prebuilt

- The four programs go into the `koopagit` command's folder, `$bin_dir` (`KOOPAGIT_BIN_DIR`,
  default `~/.local/bin`), and `koopagit` is a link to `koopagit-proc` in the same folder
  (Decision 7). Each program is copied to `<name>.new` in that folder and then moved over the old
  one with `mv -f`, so a running program is not overwritten in place.
- Customize's "Command location" menu becomes "Install location", with the note "The folder for
  KoopaGit's programs and the koopagit command." Its items: `~/.local/bin` (recommended),
  `/usr/local/bin` (needs to be writable), and Other folder. The "none" item is not offered,
  because the programs need a folder.
- The Nautilus extension comes from the archive's `integrations/nautilus/install.sh`. The
  `environment.d` file writes `KOOPAGIT_SHELL=$bin_dir/koopagit-shell`. The PATH question offers
  `$bin_dir` when it is not on `PATH`. `~/.cargo/bin` is not offered.
- **Switching between the two methods.** A prebuilt install removes the KoopaGit programs that an
  earlier build from source put into `~/.cargo/bin`. It uses `cargo uninstall <crate>` for each
  crate that `cargo install --list` shows when cargo is present, and otherwise deletes
  `$cargo_bin/koopagit-{shell,proc,merge,askpass}`. A build from source removes the regular files
  `koopagit-shell`, `koopagit-proc`, `koopagit-merge` and `koopagit-askpass` from `$bin_dir`, and
  never a link. Each removal prints one `ok` line. Without this, an old copy that comes earlier on
  `PATH` would keep running.
- `is_installed` (used by `--update`) also counts a regular file `$bin_dir/koopagit-proc`.
  `--update` in prebuilt mode keeps `$bin_dir` (`KOOPAGIT_BIN_DIR`, else the folder of an
  installed prebuilt `koopagit-proc` in `~/.local/bin` or `/usr/local/bin`, else `~/.local/bin`).
  It keeps the Nautilus and `environment.d` choices by #67's rule, and changes no `PATH`.
- `--uninstall` also removes the four regular files from `${KOOPAGIT_BIN_DIR:-~/.local/bin}`.
- The final check runs `koopagit-proc --version`, as today, and `koopagit-shell status "$HOME"`,
  which must exit with status 0. With no checkout there is no repository to read, and the check
  only proves that the helper runs. The same `$HOME` check replaces `status "$src"` on macOS in
  prebuilt mode.

### `--update` in prebuilt mode

#67's `--update` keeps working as specified there. The prebuilt method and an extracted archive add
one check, before any download or copy. The installed version is the last word of
`<installed koopagit-proc> --version`. The version to install is the release version found above,
or the archive's `VERSION`. When the two are equal, the installer prints
`KoopaGit is already up to date (<version>).` and exits with status 0, and downloads nothing
(Decision 12). Without `--update`, the installer always installs, so running it again repairs an
installation.

### Windows: install folder, Add/Remove Programs and Start Menu

These apply to both methods.

- **Where the files come from.** `Install-Files` takes the folder the programs come from instead
  of the checkout: `<checkout>\target\release` and `<checkout>\crates\koopagit-explorer\icons`
  from source, and the archive folder and its `icons` folder in prebuilt mode. The elevated step's
  `-Source` passes this folder.
- **The installer is installed too.** `Install-Files` copies the running installer into the
  install folder as `install.ps1`. The source is `$PSCommandPath`, or `<checkout>\install.ps1`
  when the script runs from `irm | iex`. `Get-KoopaGitFiles` (from #45) lists `install.ps1`, so
  uninstall removes it.
- **The Add/Remove Programs entry.** `Install-Files` writes the key
  `Software\Microsoft\Windows\CurrentVersion\Uninstall\KoopaGit`. It goes under `HKLM` when the
  scope from `Get-RegisterScope` is `machine`, and under `HKCU` when it is `user` (Decision 8).
  The elevated step already runs for the `machine` scope.

  | Value | Type | Data |
  |---|---|---|
  | `DisplayName` | `REG_SZ` | `KoopaGit` |
  | `DisplayVersion` | `REG_SZ` | the version: the last word of the installed `koopagit-proc.exe --version` |
  | `Publisher` | `REG_SZ` | `KoopaGit` |
  | `DisplayIcon` | `REG_SZ` | `<dest>\koopagit-proc.exe,0` |
  | `InstallLocation` | `REG_SZ` | `<dest>` |
  | `UninstallString` | `REG_SZ` | `"<powershell>" -NoProfile -ExecutionPolicy Bypass -File "<dest>\install.ps1" -Uninstall -Dest "<dest>" -PauseAtEnd` |
  | `QuietUninstallString` | `REG_SZ` | the same with `-Yes` instead of `-PauseAtEnd` |
  | `URLInfoAbout` | `REG_SZ` | `https://github.com/ClaveConsulting/koopagit` |
  | `NoModify` | `REG_DWORD` | `1` |
  | `NoRepair` | `REG_DWORD` | `1` |
  | `EstimatedSize` | `REG_DWORD` | the size of KoopaGit's files in `<dest>`, in KiB |

  `<powershell>` is `$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe`.
- **Start Menu.** `Install-Files` creates the folder `KoopaGit` in the Start Menu's programs
  folder: `[Environment]::GetFolderPath('CommonPrograms')` for the `machine` scope, and
  `GetFolderPath('Programs')` for `user`. It writes two shortcuts with `WScript.Shell`'s
  `CreateShortcut` (Decision 9):

  | File | Target | Arguments | Description |
  |---|---|---|---|
  | `Settings.lnk` | `<dest>\koopagit-proc.exe` | `/command:settings` | `KoopaGit settings` |
  | `About KoopaGit.lnk` | `<dest>\koopagit-proc.exe` | `/command:about` | `About KoopaGit` |

  Each shortcut's working folder is `<dest>`, and its icon is `<dest>\koopagit-proc.exe,0`.
- **Uninstall** needs no checkout. The check at today's install.ps1:916 that fails with "run the
  uninstaller from a KoopaGit checkout" is removed. Uninstall also:
  - removes the two shortcuts by name, and then the `KoopaGit` Start Menu folder when it is empty,
    following #45's rule: never `-Recurse`, and only files KoopaGit wrote;
  - removes the Add/Remove Programs key, the `HKCU` one in the non-elevated process and the `HKLM`
    one in the elevated step;
  - runs the elevated step from a copy of the running script, `%TEMP%\koopagit-uninstall-<PID>.ps1`.
    It deletes the copy afterwards. The elevated step removes `<dest>\install.ps1`, so it must not
    run that file. The installer that elevates for an install keeps today's behaviour: it runs
    `$PSCommandPath`, or the checkout's or archive's `install.ps1`.
- **`-PauseAtEnd`**, a new switch: "Wait for Enter before the window closes." Add/Remove Programs
  starts the uninstaller in a new console window, which would otherwise close before the person
  can read the result or an error. It prints `Press Enter to close this window.` as the last line,
  after success and after an error.
- **`-FromSource`**, a new switch, as in "How the installer picks the install method".
- The comment-based help lists `-FromSource` and `-PauseAtEnd`, and the `.DESCRIPTION` describes
  both methods.

### `install.sh` options

- `--from-source` is new. The header comment and `--help` list it, and the header says that
  outside a checkout the installer downloads the latest release.

## Part 4: `koopagit update` for a prebuilt installation

`update.rs` gains one branch at the start of `update()` (Decision 11):

- When `KOOPAGIT_PREBUILT` was set at compile time, the command does not look for a checkout. It
  downloads the installer from `main`, as the README's install command does, and runs it with
  `--update`. That installer is not in a checkout, so it picks the prebuilt method, and it checks
  the version first (Part 3).
  1. Prints `Checking the latest KoopaGit release...`.
  2. Downloads `https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.sh`
     (`install.ps1` on Windows) into a new temporary folder with `curl -fsSL <url> -o <file>`.
     On Windows this is `curl.exe`, which Windows 10 has included since version 1803. A failed
     download stops with `error: cannot download <url>`, followed by curl's output.
  3. Runs it with inherited stdin, stdout and stderr, and waits:

     | Platform | Program and arguments | Environment added |
     |---|---|---|
     | macOS | `sh <file> --update` | `KOOPAGIT_APPS_DIR` and `KOOPAGIT_BIN_DIR`, as #67 finds them |
     | Linux | `sh <file> --update` | `KOOPAGIT_BIN_DIR=<folder of the running koopagit-proc>` |
     | Windows | `powershell.exe -NoProfile -ExecutionPolicy Bypass -File <file> -Update -Dest <folder of koopagit-proc.exe>` | none |

  4. Removes the temporary folder. On status 0 it prints nothing more, because the installer has
     printed "up to date" or its own result. Otherwise it prints #67's error with the log path, and
     exits with status 1.
- The pending marker of #67 is not used in this branch. A failed update leaves the old version
  installed, so the next run finds the versions differ and installs again.
- A build from source keeps #67's flow unchanged.
- The pure part is a new function, `prebuilt_installer(os, exe, bin_dir, file) -> Installer`. It
  gives the program, arguments and environment for the table above, and is unit-tested for each
  `Os`. The URL is a constant per `Os`.

## Part 5: the release workflow

A new workflow, `.github/workflows/release.yml` (Decision 1):

- **Triggers:** `push` of a tag matching `v*`, and `workflow_dispatch` with no inputs. A manual run
  builds and checks everything and uploads the archives as workflow artifacts, but publishes no
  release. A person uses it to try the workflow before tagging.
- **Permissions:** `contents: read` at the top. Only the `publish` job has `contents: write`.
- **Job `version`** (`ubuntu-latest`): reads the version with `scripts/workspace-version.sh`. On a
  tag, it fails when the tag is not `v<version>`, and it writes `scripts/release-notes.sh
  <version>` into `notes.md` (the job fails when the section is missing). It outputs the version and
  whether it is a pre-release.
- **Job `build`** (needs `version`), a matrix with `fail-fast: false` over the four platforms of
  Part 2. Each runs on the runner of the table and installs the stable toolchain with the target
  (`dtolnay/rust-toolchain@stable` with `targets:`). On Linux it also installs `pkg-config` and
  `libfontconfig-dev`. It runs `scripts/package-release.sh <platform>` with `KOOPAGIT_PREBUILT=1`,
  and uploads the archive as an artifact. There is no Rust cache, so a release always builds clean.
- **Job `smoke`** (needs `build`), on `ubuntu-22.04`, `windows-latest` and `macos-latest` (arm64
  archive). It downloads the platform's artifact, extracts it, and runs the extracted installer
  without a terminal:
  - Linux: `install.sh --yes`, then checks that `~/.local/bin/koopagit-proc --version` prints the
    version, then `install.sh --uninstall --yes` with the same check reversed.
  - Windows: `install.ps1 -Yes -Dest $env:LOCALAPPDATA\Programs\KoopaGit`. It then checks the
    `HKCU` Add/Remove Programs key and its `DisplayVersion`, both Start Menu shortcuts, and the
    version resource of the installed `koopagit-proc.exe`. Then it runs the key's
    `QuietUninstallString` and checks that the key, the shortcuts and the folder are gone.
  - macOS: `install.sh --yes` with `KOOPAGIT_APPS_DIR=$HOME/Applications`, then
    `codesign --verify --deep --strict` on the installed app and `koopagit-proc --version`.
- **Job `publish`** (needs `version`, `build` and `smoke`; only on a tag). It downloads the four
  archives, writes `SHA256SUMS` with `sha256sum`, and runs
  `gh release create <tag> --verify-tag --title "KoopaGit <version>" --notes-file notes.md <files>`,
  with `--prerelease` for a pre-release. The release is published at once, not as a draft.

The smoke job needs `install.sh --uninstall --yes` to remove without asking. Today `--yes` sets
`assume_yes`, and `menu` returns the default item ("Remove KoopaGit", "Keep them") without a
terminal, so it already does. `install.ps1 -Uninstall -Yes` behaves the same through `Select-Menu`.

## Part 6: CI

`ci.yml` gains a job, `release-build`, with the matrix `ubuntu-22.04` and `windows-latest`. It runs
on every pull request and every push to `main`, in parallel with the others (Decision 13):

- Toolchain `stable`. `Swatinem/rust-cache@v2` with `key: release` and `save-if` on `main` only,
  as the other jobs.
- Linux: installs `pkg-config` and `libfontconfig-dev`.
- Runs `scripts/package-release.sh linux-x86_64` or `scripts/package-release.sh windows-x64`
  (`shell: bash`). The release configuration compiles, the Windows resource compiles, and the
  archive's layout and checks pass on every pull request. Nothing is uploaded.

macOS is not added to `release-build`. The existing `macos` job already runs `build.sh` when macOS
code changes, and the release workflow's manual run covers the rest.

## Tests

- `update.rs`: `prebuilt_installer` for each `Os` (program, arguments, environment), including a
  Linux `KOOPAGIT_BIN_DIR` taken from the binary's folder and a Windows `-Dest`. #67's tests stay
  as they are.
- `scripts/package-release.sh`, `scripts/workspace-version.sh`, `scripts/release-notes.sh` and the
  installers: `shellcheck` and PSScriptAnalyzer, as today. `scripts/release-notes.sh` gets a small
  self-check: CI's `shell` job runs it against a fixture changelog under `scripts/testdata/` with a
  present section, a missing section and an empty section.
- The CI `release-build` job runs the packaging checks of Part 2 on Linux and Windows.
- The release workflow's `smoke` job installs and uninstalls each archive, as Part 5 describes.
- Before the build is done: `sh -n install.sh`. On a macOS machine, run
  `scripts/package-release.sh macos-arm64`, extract the archive, and run its
  `install.sh --yes` with `KOOPAGIT_APPS_DIR=~/Applications`. The build must check that the app
  opens and that `install.sh --check` from outside a checkout prints the prebuilt method.

## Documentation

- `README.md`:
  - The Status note becomes: "**Status: early development.** Prebuilt releases are published for
    Windows x64, macOS (Apple silicon and Intel) and Linux x86_64; the installer downloads the
    latest one. Other platforms build from source. The programs are not code-signed yet. The
    Windows Explorer extension is experimental."
  - Install: the commands stay the same. The text says that the installer downloads the latest
    release for the machine and checks its SHA-256 checksum. It names the cases in which it builds
    from source instead (a checkout, `--from-source` / `-FromSource`, no archive for the machine).
    The step list says **Check → Setup → Prepare → Install → Finish**, with a **Build** step for a
    build from source.
  - The prerequisites table gets two parts: what a prebuilt install installs (git, and the runtime
    libraries on Linux), and what a build from source adds (today's table).
  - The recommended-setup table's Linux row: prebuilt programs and the `koopagit` command in
    `~/.local/bin`, and from source `~/.cargo/bin` as today. The Windows row adds "an Add/Remove
    Programs entry and Start Menu shortcuts".
  - The options table gains `--from-source` / `-FromSource`. The environment variables gain
    `KOOPAGIT_VERSION` (install this release instead of the latest one).
  - A short "Download by hand" part: download the archive and `SHA256SUMS` from the Releases page,
    check the checksum, extract the archive, and run the installer inside it. On macOS a browser
    download marks the app as quarantined, and the installer removes that mark.
  - **Update:** `koopagit update` downloads and installs the latest release for a prebuilt
    installation, and keeps #67's behaviour for a build from source.
  - Windows uninstall: Settings → Apps → KoopaGit → Uninstall, or `install.ps1 -Uninstall`.
- `CHANGELOG.md`: the paragraph "No releases yet. ..." becomes "KoopaGit is in early
  development." `### Added` gains the release archives, the prebuilt install, the Windows
  Add/Remove Programs entry and Start Menu shortcuts, the program icon and version resource, and
  `--from-source` / `-FromSource`. `### Changed` gains `koopagit update` for prebuilt installs.
- `CONTRIBUTING.md` gains a "Releasing" section with the steps of the release to-do below.
- `docs/divergences.md`:
  - A new row, "Installer": TortoiseGit ships an MSI that writes the Add/Remove Programs entry
    and a Start Menu folder. KoopaGit's `install.ps1` writes the entry (publisher "KoopaGit") and a
    `KoopaGit` Start Menu folder with **Settings** and **About KoopaGit**. The reason: there is no
    MSI yet (#75).
  - The `update` row's koopagit column adds "A prebuilt installation runs the installer from
    `main` with `--update`, which installs the latest release." Its reason becomes "Addition
    requested by the user (#67). A build from source updates from `origin/main`. A prebuilt
    installation updates to the latest release (#75)."

## Workflow files

- `.github/workflows/release.yml`: new (Part 5).
- `.github/workflows/ci.yml`: gains the `release-build` job (Part 6).

GitHub refuses autopilot's push of changes to `.github/workflows/`. A person pushes this branch
and lands it after the build.

## To-dos

- **Push and merge the branch.** Push `autopilot/75-releases-prebuilt-binaries-from-a-releas` and
  merge its pull request with an account that may change workflow files. Who: the owner, or a
  repository admin. When: before the merge (it is the merge). Until then nothing of this item is on
  `main`.
- **Try the release workflow by hand.** In GitHub, Actions → Release → Run workflow on `main`.
  Check that all four builds and the three smoke tests pass, and download one archive to look at.
  Who: the owner. When: after the merge. Until then, a broken release build is only found when a
  tag is pushed.
- **Publish the first release.** In `CHANGELOG.md`, rename `## [Unreleased]` to
  `## [0.1.0] - <date>`, add an empty `## [Unreleased]` above it, and update the links at the
  bottom. Commit this on `main`, then run `git tag v0.1.0` and `git push origin v0.1.0`. Who: the
  owner. When: after the merge. Until then, every install still builds from source, because no
  release exists.

## Decisions

### Decision 1: What starts a release, and what does it publish?

- **Pushing a tag `v<version>`.** The workflow checks that the tag matches the workspace version and
  that `CHANGELOG.md` has the section, then publishes the release at once. A manual run builds and
  tests without publishing.
- **A manual run with a version input.** The workflow creates the tag itself. Releasing then
  needs only the Actions page, but the workflow must also write to `main` or push tags.
- **Pushing a tag, published as a draft.** A person reviews and publishes it. The installers
  cannot see a draft, so every release needs a second manual step.

**Recommended:** pushing a tag, published at once.
**Chosen:** pushing a tag, published at once.
**Why:** a tag is already a deliberate act, and the smoke tests run before publishing. The version
check stops a tag that does not match the code. A manual run covers trying the workflow without a
tag.

### Decision 2: What is in a release asset?

- **One archive per platform, `koopagit-<version>-<platform>`, with the installer and `VERSION`
  inside, plus `SHA256SUMS`.** An extracted archive is a complete offline installer.
- **Bare programs as separate assets.** There is nothing to extract, but a platform has four to
  ten files, plus the Nautilus files and the overlay icons.
- **Archive names without the version**, so `releases/latest/download/<name>` works without
  finding the version first.

**Recommended:** one archive per platform with the version in its name.
**Chosen:** one archive per platform with the version in its name.
**Why:** a versioned name is what winget, Homebrew and people downloading by hand expect. The
installers need the latest version anyway for `--update`'s check, and one header read finds it.
Shipping the installer in the archive is what lets Decision 6 work.

### Decision 3: How are the macOS archives built?

- **Two archives, both built on the arm64 runner; x86_64 is cross-compiled.** `build.sh` gains a
  target.
- **One universal archive** (`lipo`). One download fits every Mac, at twice the size.
- **The x86_64 archive on an Intel runner.** It needs no cross-compile, but GitHub is retiring
  its Intel macOS runners.

**Recommended:** two archives from the arm64 runner.
**Chosen:** two archives from the arm64 runner.
**Why:** the issue lists the two architectures, and each download stays half the size. Rust and
`swiftc` cross-compile between the two Mac architectures with the same SDK, and no dependency uses
a native library that blocks it (Slint draws with femtovg, not Skia, on macOS). The installer picks
the archive with one `sysctl`.

### Decision 4: Which Linux system builds the Linux archive?

- **`ubuntu-22.04`, glibc 2.35.** The programs run on Ubuntu 22.04+, Debian 12+, Fedora 36+ and
  current Arch.
- **`ubuntu-latest` (24.04), glibc 2.39.** This drops Ubuntu 22.04 and Debian 12.
- **A static musl build.** The dialogs load X11, Wayland and OpenGL with `dlopen`, which a static
  musl program cannot do.

**Recommended:** `ubuntu-22.04`.
**Chosen:** `ubuntu-22.04`.
**Why:** it covers every distribution where the Nautilus extension works (Nautilus 43+ needs Debian
12 or Ubuntu 23.04), and Ubuntu 22.04 for the dialogs alone. Older systems fall back to a build
from source, through the glibc check.

### Decision 5: When does the installer download, and when does it build?

- **Download by default; build from a checkout, with `--from-source`, or when no archive fits.**
- **Download whenever an archive fits, even from a checkout.** A developer then needs
  `--from-source` to install their own changes.
- **Always ask.**

**Recommended:** download by default, but build from a checkout.
**Chosen:** download by default, but build from a checkout.
**Why:** a person running `./install.sh` in a clone wants that clone, as the README says today.
#67's `koopagit update` for a build from source runs the checkout's installer, and must still build.
The commands in the README run outside a checkout, so they download.

### Decision 6: Which installer installs a downloaded archive?

- **The archive's own installer.** The installer that downloads only picks, downloads, checks and
  extracts. Then it runs the extracted `install.sh` / `install.ps1` with the same arguments.
- **The installer that downloaded it.** There is one process and no second script.

**Recommended:** the archive's own installer.
**Chosen:** the archive's own installer.
**Why:** the README's command runs the installer from `main`, which can be newer than the latest
release. For example, a program added on `main` would be missing from the archive. With the
archive's own installer, the install logic always matches the files. The contract between `main`
and a release shrinks to the archive's name, its checksum and the installer inside it.

### Decision 7: Where do the Linux prebuilt programs go?

- **Into the `koopagit` command's folder, `~/.local/bin` by default.** That folder is on `PATH` on
  common desktops, so Nautilus finds `koopagit-shell` there.
- **A folder of their own (`~/.local/lib/koopagit`) with links in `~/.local/bin`.**
- **`~/.cargo/bin`, as a build from source does.** It creates a cargo folder on a machine without
  Rust.

**Recommended:** the `koopagit` command's folder.
**Chosen:** the `koopagit` command's folder.
**Why:** it needs no new location, variable or `PATH` entry, and `KOOPAGIT_BIN_DIR` already moves
it. The installer removes the copies of the other method (Part 3), so an old copy never shadows a
new one.

### Decision 8: How does Windows uninstall without a checkout?

- **The installer copies itself into the install folder.** The Add/Remove Programs entry runs that
  copy with `-Uninstall`. The entry goes under `HKLM` or `HKCU` with the same scope rule as the
  Explorer extension.
- **A separate small uninstall script.** It would repeat #45's file list and the elevation logic.
- **Download the installer at uninstall time.** Uninstall would then need a network connection.

**Recommended:** the installer copies itself.
**Chosen:** the installer copies itself.
**Why:** `install.ps1` already knows every file it wrote (#45's `Get-KoopaGitFiles`) and how to
elevate. An "only for you" install must not need admin rights, and so its entry goes under `HKCU`,
for the same reason as the extension's registration.

### Decision 9: Which Start Menu shortcuts?

- **Settings and About KoopaGit, in a `KoopaGit` folder.**
- **Also KoopaGitMerge and the online help.** KoopaGitMerge opens with no files, and the help is a
  web page.

**Recommended:** Settings and About KoopaGit.
**Chosen:** Settings and About KoopaGit.
**Why:** these are the two the issue asks for, and both work without a repository or a file.
Everything else starts from Explorer's menu, as in TortoiseGit.

### Decision 10: How do the Windows programs get the icon and version?

- **One `.rc` file compiled with `embed-resource` in each crate's `build.rs`, with no
  application manifest.**
- **The `winresource` crate**, which writes the `.rc` from `Cargo.toml`. It is less code, but it
  gives less control over the names.
- **Also an application manifest** (DPI awareness, UTF-8 code page). It changes runtime behaviour
  that Slint and winit already handle.

**Recommended:** one `.rc` file with `embed-resource`, and no manifest.
**Chosen:** one `.rc` file with `embed-resource`, and no manifest.
**Why:** the issue asks for a `.rc`. One file with macros keeps the four programs' values in one
place. A manifest would change behaviour that nothing here needs changed.

### Decision 11: How does `koopagit update` know a prebuilt installation?

- **A compile-time marker, `KOOPAGIT_PREBUILT`, set only by the release workflow.**
- **#67's checkout search finds nothing.** A prebuilt user with an old clone in
  `~/.local/src/koopagit` would then rebuild from that clone.
- **A marker file that the installer writes beside the programs.** On macOS it would sit inside the
  signed bundle.

**Recommended:** a compile-time marker.
**Chosen:** a compile-time marker.
**Why:** the binary knows how it was built, without guessing from the file system. Only the release
workflow sets the marker, and a person's own build never has it.

### Decision 12: When is a prebuilt installation up to date?

- **The installed `koopagit-proc --version` equals the latest release's version.**
- **Always reinstall.** This downloads tens of megabytes and restarts Finder or Explorer for nothing.

**Recommended:** compare the versions.
**Chosen:** compare the versions.
**Why:** the version is in both places already. A failed update leaves the old version, so the next
run retries without #67's marker. Running the installer without `--update` still reinstalls, for a
repair.

### Decision 13: How does CI compile the release configuration?

- **A separate `release-build` job on Linux and Windows that runs the packaging script.**
- **A `--release` step inside the existing `check` job.** It would double that job's time and
  cache.
- **The whole release workflow on every pull request.** This includes macOS and the smoke tests,
  and costs the most.

**Recommended:** a separate `release-build` job.
**Chosen:** a separate `release-build` job.
**Why:** it runs in parallel and has its own cache. It checks what a release needs (the resource
compiler and the archive layout), not only that the code compiles. macOS stays out of per-PR CI
for the reason `ci.yml` already gives.

### Decision 14: What happens when the downloaded archive does not match its checksum?

- **Stop with an error and install nothing.**
- **Fall back to a build from source.**

**Recommended:** stop with an error.
**Chosen:** stop with an error.
**Why:** a mismatch means a broken or altered download. Hiding it behind a slow build would hide the
problem too. The error names `--from-source` for a person who wants to build anyway.

### Decision 15: Does the macOS installer remove the quarantine flag?

- **Yes, on the `KoopaGit.app` it installs.**
- **No; the README tells people to remove it.**

**Recommended:** yes.
**Chosen:** yes.
**Why:** the app is ad-hoc signed until the signing item lands. macOS refuses to open such an app
when it carries the flag, and the person ran the installer to install exactly this app. A `curl`
download has no flag, so the common path is unchanged.
