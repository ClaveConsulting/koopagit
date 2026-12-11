# Documentation for prebuilt releases and the Windows install

Issue: #160

## Goal

`README.md`, `CHANGELOG.md`, `CONTRIBUTING.md` and `docs/divergences.md` describe the prebuilt
release flow that Tasks 1 to 6 of
`docs/superpowers/plans/2026-12-11-releases-prebuilt-binaries-from-a-releas.md` (#75) built. This is
Task 7 of that plan. It writes what the "Documentation" section of
`docs/superpowers/specs/2026-12-10-releases-prebuilt-binaries-from-a-releas-design.md` asks for.
That spec's decisions are settled and are not reopened here.

This changes documentation only. No script, program, workflow or test changes.

Each claim the build writes is checked against the code: `install.sh`, `install.ps1`,
`integrations/macos/install.sh`, `scripts/package-release.sh`, `scripts/release-notes.sh`,
`.github/workflows/release.yml` and `crates/koopagit-proc/src/update.rs`. Where this spec and the
code disagree, the build writes what the code does and notes the difference in its plan.

Out of scope: docs/divergences.md's "Installer" row (it landed with Task 5), the README's "Manual
install" steps (a manual build from source, unchanged), and the bug report template.

## What is there today

Line numbers are from commit f604c8d.

- `README.md:14-16`, the Status note, says there are no prebuilt releases.
- `README.md:24-120`, the Install section, describes only a build from source: the steps
  **Check → Setup → Prepare → Build → Install → Finish**, one prerequisites table of build tools,
  GUI libraries, Git and Rust, the source download into `~/.local/src/koopagit`, and the
  recommended-setup table with `~/.cargo/bin` for Linux. Its **Update** paragraph
  (`README.md:79-85`) is #67's build from source. Its options table has no `--from-source`, and
  its environment variables have no `KOOPAGIT_VERSION`.
- `README.md:122-124`, "Manual install", says "These are the steps the installer runs".
- `CHANGELOG.md:10-11` says "No releases yet. KoopaGit is in early development and is installed
  by building from source; see the [README](README.md)."
- `CONTRIBUTING.md` has no section about releases.
- `docs/divergences.md:263`, the `update (command line)` row, says there are no prebuilt
  releases.

What the code does, and the documentation must match:

- `install.sh` (header, `install.sh:3-24`) and `install.ps1` (comment-based help,
  `install.ps1:1-50`): outside a checkout they download the latest release for the machine, or
  the release `KOOPAGIT_VERSION` names, check its SHA-256 checksum against `SHA256SUMS`, and run
  the installer inside it. They build from source in a checkout, with `--from-source` /
  `-FromSource`, or when no release fits the machine (no archive for it, or no release published
  yet). `--check` prints `Install method: ...` first.
- The prebuilt steps are **Check → Setup → Prepare → Install → Finish** (`install.sh:1554`,
  `install.ps1:877`). A build from source adds **Build** before Install.
- A prebuilt install on Linux puts the four programs and the `koopagit` command into
  `KOOPAGIT_BIN_DIR` (default `~/.local/bin`). Customize offers `~/.local/bin` (recommended),
  `/usr/local/bin` (needs to be writable) and another folder. A prebuilt install removes the
  programs an earlier build from source put into `~/.cargo/bin`, and a build from source removes
  the prebuilt programs from the command's folder.
- A prebuilt install installs, when missing: git on all three systems (on macOS from the Xcode
  command-line tools when there is no other git), on Linux the GUI libraries and fontconfig and,
  when Nautilus is present, nautilus-python (`linux_runtime_packages`, `install.sh:518`). It needs
  no Rust, no C/C++ build tools and no source checkout.
- `integrations/macos/install.sh:32-34` removes the quarantine mark from the installed app.
- `install.ps1` writes an Add/Remove Programs entry and a `KoopaGit` Start Menu folder with
  **Settings** and **About KoopaGit**. Both are for every user (HKLM and the common Start Menu)
  from Program Files, and only for you (HKCU and your Start Menu) from the "only for you"
  location. The entry's uninstall command runs the `install.ps1` copied into the install folder,
  so uninstall needs no checkout.
- `koopagit update` in a prebuilt binary (`update.rs:574-656`) prints
  `Checking the latest KoopaGit release...`, downloads `install.sh` or `install.ps1` from `main`,
  and runs it with `--update` / `-Update`. The installer prints
  `KoopaGit is already up to date (<version>).` when the installed version is the latest release.
  A build from source keeps #67's flow.
- A release archive (`scripts/package-release.sh`) is `koopagit-<version>-<platform>.tar.gz`
  (`.zip` on Windows) with one top folder of the same name. That folder holds the programs,
  `VERSION`, `LICENSE`, `README.md` and `install.sh` (`install.ps1` on Windows). The platforms are
  `windows-x64`, `macos-arm64`, `macos-x86_64` and `linux-x86_64`.
- The release workflow (`.github/workflows/release.yml`, named "Release") runs on a pushed `v*`
  tag and by hand. A run by hand builds and tests the archives and publishes nothing. On a tag,
  it fails when the tag is not `v<version>` of `Cargo.toml`, and takes the release notes from the
  `## [<version>]` section of `CHANGELOG.md` (`scripts/release-notes.sh`). A version with a `-` is
  published as a pre-release.

## `README.md`

### Status note

Replace `README.md:14-16` with the text the releases spec gives (Decision 1):

> **Status: early development.** Prebuilt releases are published for Windows x64, macOS (Apple
> silicon and Intel) and Linux x86_64; the installer downloads the latest one. Other platforms
> build from source. The programs are not code-signed yet. The Windows Explorer extension is
> experimental.

### Install

The two install commands stay as they are. The text after them changes as follows, in this order.

1. **How it installs.** A new paragraph after the commands: the installer downloads the latest
   KoopaGit release for your machine from the
   [Releases page](https://github.com/ClaveConsulting/koopagit/releases), checks its SHA-256
   checksum against the release's `SHA256SUMS`, and installs it. It builds KoopaGit from source
   instead when it runs in a clone of the repository, with `--from-source` (Windows:
   `-FromSource`), or when no release fits the machine: Windows on ARM64, Linux on ARM64, Linux
   with a glibc older than 2.35 or musl, or no release published yet. It then prints one line that
   says why. A download that fails, or does not match its checksum, stops the installer, and
   nothing is installed.
2. **The wizard.** The paragraph at `README.md:39-45` says the steps are **Check → Setup → Prepare
   → Install → Finish**, and that a build from source adds a **Build** step before Install. The
   rest of the paragraph stays.
3. **Prerequisites.** The one table becomes two (Decision 2):

   "What a prebuilt install installs when it is missing:"

   | | macOS | Linux | Windows |
   |---|---|---|---|
   | Git | from the Xcode command-line tools, when there is no other git | system package | Git for Windows (winget) |
   | Libraries | built in | X11, Wayland, xkbcommon, OpenGL and fontconfig libraries (apt, dnf or pacman); nautilus-python when Nautilus is installed | built in |

   "A build from source also installs:" followed by today's table without its Git row (build
   tools, GUI libraries, Rust 1.92+), with "fontconfig headers" kept in the Linux build tools.
4. **What happens next.** The paragraph at `README.md:58-62` becomes two sentences per method: a
   prebuilt install downloads the archive into a temporary folder, removes the folder afterwards,
   and checks that the result works. A build from source downloads the source into
   `~/.local/src/koopagit` (Windows: `%LOCALAPPDATA%\KoopaGit\src`) and builds it, as today (the
   first build takes a few minutes). The sentence about the git name and email stays.
5. **Recommended setup.** In the table at `README.md:66-70`:
   - Linux, recommended location: "Prebuilt: the programs and the `koopagit` command in
     `~/.local/bin`. From source: `~/.cargo/bin` (set by cargo; change with `CARGO_HOME`), the
     `koopagit` command in `~/.local/bin`." Other locations: "Prebuilt: `/usr/local/bin` (needs to
     be writable) or any folder. From source, the command: `/usr/local/bin`, any folder, or none."
   - Windows, file-manager column, or a sentence under the table if the column gets too wide:
     "an Add/Remove Programs entry and a KoopaGit Start Menu folder with **Settings** and **About
     KoopaGit**". A sentence under the table says that from Program Files these are for every
     user, and from the "only for you" location only for you.
   - One sentence under the table for Linux: changing between a prebuilt install and a build from
     source removes the other method's programs, so an old copy does not run instead.
6. **The log.** `README.md:72-75` says "The installer's output goes to a log file" instead of "The
   build's output", since both methods write it.
7. **Download by hand.** A new part, after the Finder paragraph and before **Update**, headed in
   bold like **Update** (Decision 3):

   > **Download by hand:** download the archive for your machine
   > (`koopagit-<version>-<platform>.tar.gz`, or `.zip` for Windows) and `SHA256SUMS` from the
   > [Releases page](https://github.com/ClaveConsulting/koopagit/releases). Check the checksum,
   > extract the archive and run the installer inside it:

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

   > The installer inside an archive installs the programs next to it and downloads nothing. On
   > macOS a browser download marks the app as quarantined, and the installer removes that mark.

   The `<platform>` names are listed once: `windows-x64`, `macos-arm64` (Apple silicon),
   `macos-x86_64` (Intel) and `linux-x86_64`.
8. **Update.** The paragraph at `README.md:79-85` starts with what both methods share: run
   `koopagit update`, and your install location, `koopagit` command and file-manager integration
   stay as they are. Then (Decision 4):
   - **A prebuilt installation** downloads the installer from `main` and runs it with `--update`.
     It installs the latest release, or says `KoopaGit is already up to date (<version>).`
   - **A build from source** keeps today's text: it downloads the latest `main` into a folder of
     its own, with the folder names per system, and runs that folder's installer.
   - "Running the install command again also works." stays.
9. **Check and uninstall.** After the four commands at `README.md:87-97`, one sentence: on
   Windows you can also uninstall from **Settings → Apps → KoopaGit → Uninstall**, which runs
   `install.ps1 -Uninstall` from the install folder and needs no clone.
10. **From a clone.** `README.md:99-101` stays. It already says the installer builds the clone.
11. **Options table.** A new row after `--update` / `-Update`:
    `| --from-source / -FromSource | Build KoopaGit from source instead of downloading a release |`.
    The `--check` / `-Check` row says "Report the install method, and what's installed and what's
    missing".
12. **Environment variables.** `KOOPAGIT_VERSION` is added first: "install this release (for
    example `0.1.0`) instead of the latest one". `KOOPAGIT_BIN_DIR` says "where to put the
    `koopagit` command, and on Linux the prebuilt programs; macOS and Linux". `KOOPAGIT_SRC` and
    `CARGO_BUILD_JOBS` say "for a build from source".

### Manual install

`README.md:124` says "These are the steps the installer runs for a build from source, if you'd
rather do them yourself." Nothing else in that section changes.

## `CHANGELOG.md`

- The paragraph at `CHANGELOG.md:10-11` becomes "KoopaGit is in early development." The first
  release's notes start with this line.
- `### Added` gains, after today's entries, one entry each:
  - Release archives for Windows x64, macOS (Apple silicon and Intel) and Linux x86_64, with a
    `SHA256SUMS` file, published by a release workflow when a version tag is pushed.
  - The installers download and install the latest release, after checking its SHA-256 checksum.
    `KOOPAGIT_VERSION` installs another release. They build from source in a clone, with
    `--from-source` / `-FromSource`, or when no release fits the machine.
  - `install.sh --from-source` and `install.ps1 -FromSource` build from source instead of
    downloading a release.
  - On Windows, the installer adds KoopaGit to Add/Remove Programs (uninstall from Settings →
    Apps, with no clone needed) and adds a KoopaGit Start Menu folder with Settings and About
    KoopaGit.
  - The Windows programs show the KoopaGit icon and carry a version resource. The macOS app's
    bundle version is the KoopaGit version.
- `### Changed` gains: "`koopagit update` installs the latest release for a prebuilt
  installation. A build from source still updates from `main`."

## `CONTRIBUTING.md`

A new section, "## Releasing", after "## Before you open a pull request" and before
"## License" (Decision 5). Its steps, in order:

1. **Try the release workflow first.** In GitHub, **Actions → Release → Run workflow** on `main`.
   It builds the four archives and runs the install and uninstall tests, and publishes nothing.
   Download one archive from the run to look at.
2. **Set the version.** The version is `[workspace.package] version` in `Cargo.toml`, in Semantic
   Versioning. When it changes, run `cargo build` so `Cargo.lock` follows, since the release
   builds with `--locked`. A version with a `-` (for example `0.2.0-rc.1`) is published as a
   pre-release, which the installers only install with `KOOPAGIT_VERSION`.
3. **Write the changelog.** In `CHANGELOG.md`, rename `## [Unreleased]` to
   `## [<version>] - <YYYY-MM-DD>`, add an empty `## [Unreleased]` above it, and update the links
   at the bottom: `[Unreleased]` compares `v<version>...HEAD`, and `[<version>]` points to the
   release tag. The release notes are this section, so the release fails when it is missing or
   empty.
4. **Commit on `main`, then tag and push the tag:** `git tag v<version>` and
   `git push origin v<version>`. The tag must be `v` and the version in `Cargo.toml`, or the
   workflow fails before it builds.
5. The workflow publishes the release with the four archives and `SHA256SUMS` once the builds and
   the install tests pass. From then on the installers and `koopagit update` install it.

## `docs/divergences.md`

The `update (command line)` row at `docs/divergences.md:263`, as the releases spec says:

- The KoopaGit column keeps today's text, which describes a build from source, and adds: "A
  prebuilt installation runs the installer from `main` with `--update`, which installs the latest
  release."
- The reason becomes: "Addition requested by the user (#67). A build from source updates from
  `origin/main`. A prebuilt installation updates to the latest release (#75)."

No other row changes. The "Installer" row is already there.

## Checks

- Every command name, option, environment variable, path, message and step list in the new text
  is found in the code named under "What is there today".
- The Markdown tables keep the same number of cells in every row, and every link target exists
  (the `#windows` anchor, `README.md`, the Releases page URL).
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and
  `cargo test --workspace --locked` pass, as for every change, though no code changes.

## To-dos

None.

## Decisions

### Decision 1: Does the Status note claim prebuilt releases before the first one is published?

- **The releases spec's text, as is.** It says releases are published, and the installer
  downloads the latest one.
- **A softer text until the first release.** For example "Prebuilt releases will be published";
  someone must change it again after `v0.1.0`.

**Recommended:** the releases spec's text, as is.
**Chosen:** the releases spec's text, as is.
**Why:** the releases spec settles the wording, and its to-do publishes `v0.1.0` right after the
merge. Until then, the installer prints "No KoopaGit release is published yet; building from
source." and still installs, so nobody is stuck.

### Decision 2: How is the prerequisites table split?

- **Two tables.** One for what a prebuilt install installs, one for what a build from source adds.
- **One table with a column or row group per method.** Fewer headings, but each cell must say
  which method it is for.

**Recommended:** two tables.
**Chosen:** two tables.
**Why:** most readers get a prebuilt install and read only the first, short table. The second
table is today's, so its rows need no new wording.

### Decision 3: How does "Download by hand" check the checksum?

- **A command per system.** `sha256sum -c` on Linux and `shasum -a 256 -c` on macOS over the
  archive's line of `SHA256SUMS`, and `Get-FileHash` on Windows with a comparison by eye.
- **Only a sentence** that says to compare the SHA-256 with `SHA256SUMS`.

**Recommended:** a command per system.
**Chosen:** a command per system.
**Why:** the `grep ... | sha256sum -c` form checks only the downloaded archive, so it does not fail
on the three archives that were not downloaded. PowerShell 5.1 has no checking command, so
Windows shows the hash to compare.

### Decision 4: How does the Update paragraph tell the two methods apart?

- **One paragraph with two bullets**, prebuilt first, after the shared sentence.
- **Two separate paragraphs**, each repeating what stays as it is.

**Recommended:** one paragraph with two bullets.
**Chosen:** one paragraph with two bullets.
**Why:** the command and what it keeps are the same for both, and only the source of the new
version differs. A person does not need to know which method they used to run it.

### Decision 5: What does CONTRIBUTING's Releasing section cover beyond the releases spec's to-do?

- **The to-do's steps only:** try the workflow by hand, rename `## [Unreleased]`, commit, tag,
  push the tag.
- **The to-do's steps, plus the version in `Cargo.toml` and `Cargo.lock`, and pre-releases.**

**Recommended:** the to-do's steps, plus the version and pre-releases.
**Chosen:** the to-do's steps, plus the version and pre-releases.
**Why:** the to-do was written for `0.1.0`, which `Cargo.toml` already holds. Every later release
must change the version first, or the workflow fails on the tag check, and a stale `Cargo.lock`
fails the `--locked` build.
