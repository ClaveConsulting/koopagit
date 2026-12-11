# KoopaGit

[![CI](https://github.com/ClaveConsulting/koopagit/actions/workflows/ci.yml/badge.svg)](https://github.com/ClaveConsulting/koopagit/actions/workflows/ci.yml)
[![License: GPL v3+](https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg)](LICENSE)

KoopaGit is a Git client for Windows, macOS and Linux, written in Rust, and a
homage to [TortoiseGit](https://tortoisegit.org/). It takes its dialogs,
workflow and file-manager integration from TortoiseGit, and it is free to
differ from it. It adds file-manager context menus and status icons, and has
dialogs modelled on TortoiseGit's: Commit, Log, Diff, Merge, Rebase,
Push/Pull/Fetch, Blame, Settings and the rest. KoopaGitMerge is the diff and
conflict viewer.

> **Status: early development.** Prebuilt releases are published for Windows
> x64, macOS (Apple silicon and Intel) and Linux x86_64; the installer
> downloads the latest one. Other platforms build from source. The programs
> are not code-signed yet. The Windows Explorer extension is experimental.

| Platform | File manager integration |
|---|---|
| macOS 12+ | Finder Sync extension (badges + context menu) |
| Linux | Nautilus (GNOME Files) 43+ extension (emblems + context menu) |
| Windows 10/11 | Explorer shell extension (context menu; experimental) |

## Install

**macOS and Linux**, in a terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.sh | sh
```

**Windows**, in PowerShell (not as administrator; it asks for admin rights
once, when it needs them):

```powershell
irm https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.ps1 | iex
```

The installer downloads the latest KoopaGit release for your machine from the
[Releases page](https://github.com/ClaveConsulting/koopagit/releases), checks
its SHA-256 checksum against the release's `SHA256SUMS`, and installs it. It
builds KoopaGit from source instead when it runs in a clone of the repository,
with `--from-source` (Windows: `-FromSource`), or when no release fits the
machine: Windows on ARM64, Linux on ARM64, Linux with a glibc older than 2.35
or musl, or no release published yet. In that last case it prints one line that
says why, and `--check` (`-Check`) always reports the install method. A
download that fails, or does not match its checksum, stops the installer, and
nothing is installed.

The installer is a full-screen wizard with a progress bar: **Check →
Setup → Prepare → Install → Finish**. A build from source adds a **Build**
step before Install. After checking your system it
shows the recommended setup. Press Enter to install with it, or choose
**Customize...** to pick the install location, where the `koopagit` command
goes, the file-manager integration and PATH changes yourself. Use the arrow
keys (or the item's number) to choose, and Enter to confirm.

What a prebuilt install installs when it's missing:

| | macOS | Linux | Windows |
|---|---|---|---|
| Git | from the Xcode command-line tools, when there is no other git | system package | Git for Windows (winget) |
| Libraries | built in | X11, Wayland, xkbcommon, OpenGL and fontconfig libraries (apt, dnf or pacman); nautilus-python when Nautilus is installed | built in |

A build from source also installs:

| | macOS | Linux | Windows |
|---|---|---|---|
| Build tools | Xcode command-line tools | C compiler, pkg-config, fontconfig headers (apt, dnf or pacman) | Visual Studio 2022 Build Tools, C++ workload (winget) |
| GUI libraries | built in | X11, Wayland, xkbcommon and OpenGL libraries (apt, dnf or pacman) | built in |
| Rust 1.92+ | rustup | rustup | rustup |

A prebuilt install downloads the archive into a temporary folder, removes the
folder afterwards, and checks that the result works. A build from source
downloads the source into `~/.local/src/koopagit` (Windows:
`%LOCALAPPDATA%\KoopaGit\src`) and builds it, then installs it and checks that
the result works. The first build takes a few minutes. Either way, the
installer also offers to set your git name and email if they're missing, like
TortoiseGit's first-start wizard does.

The recommended setup, and the install locations **Customize...** offers:

| | Recommended install location | Other locations | File manager |
|---|---|---|---|
| macOS | `/Applications/KoopaGit.app`, `koopagit` command in `~/.local/bin` | `~/Applications` (only for you), any folder | Finder extension, enabled for you; Finder restarts |
| Linux | Prebuilt: the programs and the `koopagit` command in `~/.local/bin`. From source: `~/.cargo/bin` (set by cargo; change with `CARGO_HOME`), the `koopagit` command in `~/.local/bin` | Prebuilt: `/usr/local/bin` (needs to be writable) or any folder. From source, the command: `/usr/local/bin`, any folder, or none | Nautilus extension and emblems; log out and back in once |
| Windows | `C:\Program Files\KoopaGit` (asks for admin rights), added to your `PATH` | `%LOCALAPPDATA%\Programs\KoopaGit` (only for you, no admin rights), any folder | Explorer extension off by default (experimental, see [Windows](#windows)); an Add/Remove Programs entry and a KoopaGit Start Menu folder with **Settings** and **About KoopaGit** |

On Windows, the Add/Remove Programs entry and the Start Menu folder are for
every user when you install into Program Files, and only for you when you
install into the "only for you" location. On Linux, changing between a prebuilt
install and a build from source removes the other method's programs, so an old
copy does not run instead.

An existing installation is updated where it is. The installer's output goes to
a log file (`~/Library/Logs/KoopaGit/install.log`,
`~/.local/state/koopagit/install.log`, or `%LOCALAPPDATA%\KoopaGit\install.log`);
if a step fails, the wizard shows the end of the log.

If Finder doesn't show KoopaGit, turn it on in **System Settings → General →
Login Items & Extensions → Finder**. To limit Finder's badges and menus to
some folders, list them one per line in `~/.config/koopagit/finder-roots`.

**Download by hand:** download the archive for your machine
(`koopagit-<version>-<platform>.tar.gz`, or `.zip` for Windows) and `SHA256SUMS`
from the [Releases page](https://github.com/ClaveConsulting/koopagit/releases).
Check the checksum, extract the archive and run the installer inside it:

```sh
grep koopagit-<version>-linux-x86_64.tar.gz SHA256SUMS | sha256sum -c      # macOS: shasum -a 256 -c
tar -xzf koopagit-<version>-linux-x86_64.tar.gz
./koopagit-<version>-linux-x86_64/install.sh
```

```powershell
(Get-FileHash .\koopagit-<version>-windows-x64.zip).Hash   # compare with its line in SHA256SUMS
Expand-Archive .\koopagit-<version>-windows-x64.zip .
powershell -ExecutionPolicy Bypass -File .\koopagit-<version>-windows-x64\install.ps1
```

The `<platform>` is `windows-x64`, `macos-arm64` (Apple silicon),
`macos-x86_64` (Intel) or `linux-x86_64`. The installer inside an archive
installs the programs next to it and downloads nothing. On macOS a browser
download marks the app as quarantined, and the installer removes that mark.

**Update:** run `koopagit update`. Your install location, `koopagit` command and
file-manager integration stay as they are.

- A prebuilt installation downloads the installer from `main` and runs it with
  `--update`. It installs the latest release, or says
  `KoopaGit is already up to date (<version>).`
- A build from source downloads the latest `main` into a folder of its own and
  runs that folder's installer with `--update`. The checkout you installed from
  is not changed, whatever branch or changes it has. The folder is
  `~/Library/Caches/KoopaGit/update` on macOS, `~/.cache/koopagit/update` on
  Linux and `%LOCALAPPDATA%\KoopaGit\update` on Windows. It keeps the build, so
  later updates are faster. Uninstalling removes it.

Running the install command again also works.

**Check** what's installed and what's missing, without changing anything,
or **uninstall**:

```sh
curl -fsSL https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.sh | sh -s -- --check
curl -fsSL https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.sh | sh -s -- --uninstall
```

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.ps1))) -Check
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.ps1))) -Uninstall
```

On Windows you can also uninstall from **Settings → Apps → KoopaGit →
Uninstall**, which runs `install.ps1 -Uninstall` from the install folder and
needs no clone.

From a clone, run `./install.sh` (Windows:
`powershell -ExecutionPolicy Bypass -File .\install.ps1`) with the same
options. The installer then builds that clone instead of downloading one.

| Option (`install.sh` / `install.ps1`) | Effect |
|---|---|
| `--check` / `-Check` | Report the install method, and what's installed and what's missing |
| `--uninstall` / `-Uninstall` | Remove KoopaGit (asks before deleting your settings) |
| `--yes` / `-Yes` | Install with the recommended setup without asking |
| `--update` / `-Update` | Update the existing installation with its current settings, without asking |
| `--from-source` / `-FromSource` | Build KoopaGit from source instead of downloading a release |
| `-Explorer` (Windows only) | Register the Explorer extension without asking |
| `-Dest <folder>` (Windows only) | Install somewhere other than `C:\Program Files\KoopaGit` |

Environment variables: `KOOPAGIT_VERSION` (install this release, for example
`0.1.0`, instead of the latest one), `KOOPAGIT_SRC` (where to download the
source, for a build from source),
`KOOPAGIT_BIN_DIR` (where to put the `koopagit` command, and on Linux the
prebuilt programs; macOS and Linux), `KOOPAGIT_APPS_DIR` (where to put
`KoopaGit.app`; macOS), and `CARGO_BUILD_JOBS` (for a build from source). If
you don't set `CARGO_BUILD_JOBS`, the installer allows one parallel build job
per 3 GiB of RAM so the build doesn't run out of memory.

The Windows installer is new. If it fails, follow the [manual steps](#windows)
and [open an issue](https://github.com/ClaveConsulting/koopagit/issues).

## Manual install

These are the steps the installer runs for a build from source, if you'd
rather do them yourself.

### Requirements (all platforms)

- **Rust 1.92 or newer**, installed with [rustup](https://rustup.rs/).
- **Git** on `PATH`. KoopaGit runs `git` for every operation that changes a
  repository. To use a different binary, set `KOOPAGIT_GIT=/path/to/git`.

Then get the source:

```sh
git clone https://github.com/ClaveConsulting/koopagit.git
cd koopagit
```

### macOS

Prerequisites: the Xcode command-line tools (`xcode-select --install`). You
don't need the full Xcode.

```sh
integrations/macos/install.sh                # installs /Applications/KoopaGit.app
# or, without admin rights:
integrations/macos/install.sh ~/Applications
```

The script does the following:

1. Builds the Rust binaries and the Finder Sync extension.
2. Packages them as `KoopaGit.app` (ad-hoc signed, for local use).
3. Registers and enables the extension, then restarts Finder.
4. Installs a `koopagit` command into `~/.local/bin` (set `KOOPAGIT_BIN_DIR`
   to put it elsewhere).

Run it again to update.

If the script says the extension is not enabled, turn it on as described in
[Install](#install).

For details, see [integrations/macos/README.md](integrations/macos/README.md).

**Uninstall:**

```sh
pluginkit -e ignore -i dev.koopagit.FinderSync
rm -rf /Applications/KoopaGit.app ~/.local/bin/koopagit   # or ~/Applications/KoopaGit.app
killall Finder
```

### Linux (Nautilus)

The extension needs nautilus-python 4.x, which means Nautilus 43 or newer.
That is Ubuntu 23.04+, Debian 12+, Fedora 37+ or a current Arch.

**1. Install build tools, the libraries the dialogs open windows with, and the
Nautilus Python bindings:**

```sh
# Debian / Ubuntu
sudo apt install build-essential pkg-config libfontconfig-dev git python3-nautilus \
    libxkbcommon0 libxkbcommon-x11-0 libx11-6 libx11-xcb1 libxcursor1 libxrandr2 libxi6 \
    libwayland-client0 libwayland-cursor0 libwayland-egl1 libegl1 libgl1
# Fedora
sudo dnf install gcc pkgconf-pkg-config fontconfig-devel git nautilus-python \
    libxkbcommon libxkbcommon-x11 libX11 libX11-xcb libXcursor libXrandr libXi \
    libwayland-client libwayland-cursor libwayland-egl mesa-libEGL mesa-libGL
# Arch
sudo pacman -S --needed base-devel fontconfig git python-nautilus \
    libxkbcommon libxkbcommon-x11 libx11 libxcursor libxrandr libxi wayland libglvnd
```

A desktop install usually has the GUI libraries already. Minimal systems such
as Ubuntu on WSL don't, and the dialogs then stop with
`libxkbcommon-x11.so is not installed`. The dialogs run under WSLg on Windows
11; leave out `python3-nautilus` there if you don't use Nautilus.

**2. Build and install the binaries** (into `~/.cargo/bin`):

```sh
cargo install --locked --path crates/koopagit-shell   # menus + status helper
cargo install --locked --path crates/koopagit-proc    # the dialogs
cargo install --locked --path crates/koopagit-merge   # KoopaGitMerge
cargo install --locked --path crates/koopagit-askpass # credential prompt for git and ssh
```

**3. Install the Nautilus extension and emblems**, then restart Nautilus:

```sh
integrations/nautilus/install.sh
nautilus -q
```

Nautilus can only use the extension if it finds `koopagit-shell`. If the
KoopaGit menu or emblems don't appear, your desktop session probably doesn't
have `~/.cargo/bin` on `PATH`. Point Nautilus at the helper directly, then log
out and back in:

```sh
mkdir -p ~/.config/environment.d
echo 'KOOPAGIT_SHELL=${HOME}/.cargo/bin/koopagit-shell' > ~/.config/environment.d/koopagit.conf
```

To get a `koopagit` command like the one on macOS, create a symlink:
`ln -s ~/.cargo/bin/koopagit-proc ~/.local/bin/koopagit`.

For details, see [integrations/nautilus/README.md](integrations/nautilus/README.md).

**Update:** `git pull`, then repeat steps 2 and 3.

**Uninstall:**

```sh
cargo uninstall koopagit-shell koopagit-proc koopagit-merge koopagit-askpass
rm ~/.local/share/nautilus-python/extensions/koopagit_nautilus.py
rm ~/.local/share/icons/hicolor/scalable/emblems/emblem-koopagit-*.svg
rm -f ~/.local/bin/koopagit ~/.config/environment.d/koopagit.conf
nautilus -q
```

### Windows

Prerequisites:

- Rust with the default MSVC toolchain. rustup asks you to install the
  **Visual Studio Build Tools** (workload "Desktop development with C++") if
  they are missing.
- [Git for Windows](https://gitforwindows.org/).

**1. Build** (in a normal PowerShell, from the repository folder):

```powershell
cargo build --release -p koopagit-proc -p koopagit-merge -p koopagit-askpass -p koopagit-explorer
```

**2. Install** (in an **administrator** PowerShell, from the repository folder):

```powershell
$dest = "$env:ProgramFiles\KoopaGit"
New-Item -ItemType Directory -Force $dest, "$dest\icons" | Out-Null
Copy-Item target\release\koopagit-proc.exe, target\release\koopagit-merge.exe,
          target\release\koopagit-askpass.exe, target\release\koopagit_explorer.dll $dest
Copy-Item crates\koopagit-explorer\icons\*.ico "$dest\icons"
```

At this point you can open the dialogs from a terminal, for example
`& "$env:ProgramFiles\KoopaGit\koopagit-proc.exe" log`. Add the folder to your
`PATH` to type just `koopagit-proc log`.

**3. Explorer context menu (experimental).** The extension type-checks, but it
has never been loaded into Explorer. Try it only if you are fine with
restarting Explorer, or unregistering the extension, if something goes wrong.

```powershell
regsvr32 "$env:ProgramFiles\KoopaGit\koopagit_explorer.dll"   # every user, as administrator
Stop-Process -Name explorer        # Windows restarts it automatically
```

The DLL registers itself with the path it was loaded from. To register it only
for yourself, without administrator rights, run
`regsvr32 /n /i:user koopagit_explorer.dll` instead. Overlay icons may not show
for such a registration: Windows documents the overlay keys only for all users.
On Windows 11 the menu is under **Show more options**. The extension uses its
own CLSIDs, so it can be installed next to TortoiseGit.

Status overlay icons need the `icons` folder next to the DLL (copied above)
and an Explorer restart.

For details, see [crates/koopagit-explorer/README.md](crates/koopagit-explorer/README.md).

**Uninstall** (administrator PowerShell):

```powershell
regsvr32 /u "$env:ProgramFiles\KoopaGit\koopagit_explorer.dll"
Stop-Process -Name explorer
Remove-Item -Recurse "$env:ProgramFiles\KoopaGit"
```

A registration made only for you is removed with
`regsvr32 /u /n /i:user koopagit_explorer.dll`, without administrator rights.

If Explorer still has the DLL loaded, restart Explorer again and retry the
`Remove-Item`.

## Using KoopaGit

The usual way to use KoopaGit is the file manager: right-click a file or
folder inside a repository. You can also open the dialogs from a terminal,
with either of these syntaxes:

```sh
koopagit log                          # conventional subcommands
koopagit commit src/main.rs
koopagit help log                     # a command's options
koopagit /command:log /path:.         # TortoiseGitProc's syntax
koopagit log --wait                   # wait until the dialog closes
```

A dialog command opens its dialog and returns to the prompt at once, like
TortoiseGitProc. Add `--wait` (`/wait` in TortoiseGitProc's syntax) to wait
until the dialog closes; the command then exits with status 0 when the dialog
succeeded and 1 otherwise. Help, usage errors and `koopagit update` always run
in the terminal. If no dialog opens, run the command again with `--wait` to see
the error in the terminal.

The `koopagit` command is `koopagit-proc`, under whatever name you installed
it.

### Open clone links (tgit://)

KoopaGit opens the Clone dialog, with the URL filled in, for
`koopagit-proc /urlhandler <url>`. It accepts `tgit://clone/<url>`,
`github-windows://openRepo/<url>`, `x-github-client://openRepo/<url>`,
`smartgit://cloneRepo/<url>` and `git://` links. The installers do not
register these link types, so a browser does not hand them to KoopaGit until
you register them yourself.

**Windows.** Save this as `tgit.reg`, change the install folder, and open it:

```reg
Windows Registry Editor Version 5.00

[HKEY_CURRENT_USER\Software\Classes\tgit]
@="URL:tgit Protocol"
"URL Protocol"=""

[HKEY_CURRENT_USER\Software\Classes\tgit\shell\open\command]
@="\"C:\\Program Files\\KoopaGit\\koopagit-proc.exe\" /urlhandler \"%1\""
```

Repeat it with `smartgit`, `github-windows` or `x-github-client` in place of
`tgit` for those links.

**Linux.** Create `~/.local/share/applications/koopagit-url.desktop`:

```ini
[Desktop Entry]
Type=Application
Name=KoopaGit clone link
Exec=koopagit-proc /urlhandler %u
NoDisplay=true
MimeType=x-scheme-handler/tgit;
```

Then make it the handler:

```sh
xdg-mime default koopagit-url.desktop x-scheme-handler/tgit
```

`%u` must be its own argument, because the desktop entry specification does
not expand a field code inside a word.

**macOS.** Not available yet. A link reaches an app only through the app's
`Info.plist` (`CFBundleURLTypes`) and an Apple Event handler in
`KoopaGit.app`, and KoopaGit does not have these yet.

Settings are stored in `~/.config/koopagit/settings.ini`. On Windows the file
is `%APPDATA%\koopagit\settings.ini`. Set `KOOPAGIT_SETTINGS` to use another
file. The setting names are the same as TortoiseGit's.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The crate layout and the shell-extension flow are described in
[docs/architecture.md](docs/architecture.md). Where KoopaGit differs from
TortoiseGit, and why, is listed in [docs/divergences.md](docs/divergences.md).

See [CONTRIBUTING.md](CONTRIBUTING.md) before you open a pull request, and
[SECURITY.md](SECURITY.md) to report a vulnerability.

## License

KoopaGit is free software: you can redistribute it and/or modify it under the
terms of the [GNU General Public License](LICENSE), version 3 or (at your
option) any later version.

KoopaGit is not affiliated with the TortoiseGit project. It is inspired by
TortoiseGit and follows much of its behaviour, and TortoiseGit is also licensed
under the GPL.

The diff view bundles the Cascadia Code font
(`crates/koopagit-ui/ui/fonts/CascadiaCode-Regular.ttf`), Copyright (c) 2019 -
Present, Microsoft Corporation, with Reserved Font Name Cascadia Code. It is
licensed under the SIL Open Font License, Version 1.1; see
[crates/koopagit-ui/ui/fonts/OFL.txt](crates/koopagit-ui/ui/fonts/OFL.txt).
