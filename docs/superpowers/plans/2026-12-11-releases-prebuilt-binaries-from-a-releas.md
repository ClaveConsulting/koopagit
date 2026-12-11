# Task plan: releases with prebuilt binaries, and a proper Windows install

**Goal:** a tag builds and publishes one archive per platform, and the installers and
`koopagit update` install from it instead of compiling.

**Spec:** `docs/superpowers/specs/2026-12-10-releases-prebuilt-binaries-from-a-releas-design.md`

## Drift

- The spec cites "today's install.ps1:916" for the checkout check in uninstall. It is at line 916
  in the tree too; it is removed as the spec says.
- `scripts/` does not exist yet; this build creates it.
- `shellcheck` is not installed on the build machine. It runs from the `koalaman/shellcheck`
  Docker image instead. CI runs it as today.
- The build machine is macOS, so the Linux and Windows parts are checked with `sh -n`, PowerShell
  7's parser and PSScriptAnalyzer, a Docker container for the Linux installer, and CI's
  `release-build` job. The Windows resource is only compiled on CI.
- The spec's macOS test installs an archive into `~/Applications`. The build machine already has
  KoopaGit in `/Applications` with its Finder extension on, and that install would unregister it.
  The test runs in a sandbox instead: a temporary `HOME` and `KOOPAGIT_APPS_DIR`, a local
  `python3 -m http.server` as the release site (a copy of `install.sh` with `RELEASES_URL` pointed
  at it, and `KOOPAGIT_VERSION` set), and stand-in `pluginkit` and `killall` scripts first on
  `PATH`. The app is unregistered with `lsregister -u` afterwards.

## Global constraints

- One version: `[workspace.package] version` in `Cargo.toml`; the numeric version is the part
  before any `-`. Tag `v<version>`.
- Product name "KoopaGit" in user-visible text; identifiers stay `koopagit`.
- Asset names: `koopagit-<version>-windows-x64.zip`, `koopagit-<version>-macos-arm64.tar.gz`,
  `koopagit-<version>-macos-x86_64.tar.gz`, `koopagit-<version>-linux-x86_64.tar.gz`, `SHA256SUMS`.
- Release URL base: `https://github.com/ClaveConsulting/koopagit/releases`.
- `KOOPAGIT_PREBUILT=1` is set only by the release workflow; read with `option_env!`.
- Message texts are verbatim from the spec (download, checksum, fallback, up-to-date lines).
- No application manifest on Windows. No code signing.
- Every change ends with `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and
  `cargo test` passing; scripts pass `shellcheck` and PSScriptAnalyzer.

## File list

- `scripts/workspace-version.sh`: prints the workspace version (the one `sed` expression).
- `scripts/release-notes.sh`: prints a version's `CHANGELOG.md` section.
- `scripts/test-release-notes.sh`, `scripts/testdata/CHANGELOG.md`: the self-check and its fixture.
- `scripts/package-release.sh`: builds, lays out, checks and archives one platform.
- `assets/windows/koopagit.rc`, `assets/windows/KoopaGit.ico`: the Windows resource and icon.
- `assets/logo/ico.py`, `assets/logo/render.sh`: write the `.ico`.
- `crates/koopagit-{proc,merge,askpass,explorer}/build.rs` and their `Cargo.toml`: embed the resource.
- `Cargo.toml`, `Cargo.lock`: `embed-resource` in `[workspace.dependencies]`.
- `integrations/macos/{Host,FinderSync}/Info.plist`: placeholder versions.
- `integrations/macos/build.sh`: workspace version, `KOOPAGIT_TARGET`, `--locked`.
- `integrations/macos/install.sh`: `KOOPAGIT_PREBUILT_APP`, quarantine removal.
- `install.sh`: install method choice, download and check, prebuilt install on macOS and Linux.
- `install.ps1`: install method choice, download and check, prebuilt install, Add/Remove Programs,
  Start Menu, uninstall without a checkout, `-FromSource`, `-PauseAtEnd`.
- `crates/koopagit-proc/src/update.rs`: the prebuilt branch of `koopagit update`.
- `.github/workflows/ci.yml`: `release-build` job, release-notes self-check.
- `.github/workflows/release.yml`: the release workflow.
- `README.md`, `CHANGELOG.md`, `CONTRIBUTING.md`, `docs/divergences.md`: documentation.

## Tasks

### Task 1: program icon and version resources

Deliverable: the Windows programs carry the icon and version resource, the DLL a version
resource, and the macOS bundle versions come from the workspace version.
Spec: "The version", Part 1 "Windows resources" and "macOS bundle versions"; the build.sh parts of
Part 2 (`KOOPAGIT_TARGET`, `--locked`).
Files: `scripts/workspace-version.sh`, `assets/windows/*`, `assets/logo/ico.py`,
`assets/logo/render.sh`, the four `build.rs` and manifests, `Cargo.toml`, `Cargo.lock`, both
`Info.plist`, `integrations/macos/build.sh`.
Produces: `scripts/workspace-version.sh` (no arguments, prints the version);
`KOOPAGIT_TARGET=<triple> integrations/macos/build.sh [out]`, which leaves the binaries in
`target/<triple>/release`.
Test: `workspace-version.sh` prints `0.1.0`; `build.sh` gives `CFBundleShortVersionString` `0.1.0`
and passes `codesign --verify`; the `.ico` holds five PNG images; `cargo check --target
x86_64-pc-windows-msvc` is not possible here, so CI's `release-build` covers the resource.

### Task 2: release archives and packaging script

Deliverable: `scripts/package-release.sh <platform> [<out>]` writes a checked archive, and
`scripts/release-notes.sh` prints a changelog section.
Spec: Part 2 (Names, Contents, `scripts/package-release.sh`, `release-notes.sh`), Tests.
Files: `scripts/package-release.sh`, `scripts/release-notes.sh`, `scripts/test-release-notes.sh`,
`scripts/testdata/CHANGELOG.md`.
Produces: archive `<out>/koopagit-<version>-<platform>.<ext>`, and the extracted folder beside
it; `release-notes.sh <version>` exits 1 on a missing or empty section.
Test: the self-check fails first, then passes; `package-release.sh macos-arm64` builds and checks.

### Task 3: CI release build and the release workflow

Deliverable: `ci.yml` gains `release-build` and the release-notes self-check, and
`release.yml` builds, smoke-tests and publishes on a tag.
Spec: Part 5, Part 6, Decision 1, Decision 13, "Workflow files".
Files: `.github/workflows/ci.yml`, `.github/workflows/release.yml`.
Test: both files parse as YAML; `actionlint` from Docker where available.

### Task 4: install.sh and the macOS install script download a release

Deliverable: `install.sh` picks the install method, downloads and checks an archive, and installs
prebuilt programs on macOS and Linux; it builds from source as today otherwise.
Spec: Part 3 (all but the Windows subsection), Decisions 5, 6, 7, 12, 14, 15.
Files: `install.sh`, `integrations/macos/install.sh`, `integrations/nautilus/install.sh` (warning
text only).
Produces: `install.sh --from-source`; `KOOPAGIT_VERSION`; `KOOPAGIT_PREBUILT_APP` for
`integrations/macos/install.sh`.
Test: `sh -n`, shellcheck; on this Mac: package `macos-arm64`, extract, run its `install.sh --yes`
with `KOOPAGIT_APPS_DIR=~/Applications`, and `install.sh --check` outside a checkout prints the
install method; Linux prebuilt install and uninstall of a hand-made archive in a Docker container.

### Task 5: install.ps1 downloads a release and registers in Windows

Deliverable: `install.ps1` picks the install method, installs prebuilt programs, writes the
Add/Remove Programs entry and Start Menu shortcuts, and uninstalls without a checkout.
Spec: Part 3 (method, finding, checking, Windows subsection), Decisions 8 and 9.
Files: `install.ps1`.
Produces: `-FromSource`, `-PauseAtEnd`; `UninstallString` and `QuietUninstallString` used by the
release workflow's smoke job.
Test: PowerShell 7 parses it, PSScriptAnalyzer with the repo settings finds nothing, and
`-Check` on this Mac is not possible; the smoke job runs it on Windows.

### Task 6: koopagit update for a prebuilt installation

Deliverable: a binary built with `KOOPAGIT_PREBUILT` runs the installer from `main` with
`--update` / `-Update` instead of looking for a checkout.
Spec: Part 1 "The prebuilt marker", Part 4, Decision 11.
Files: `crates/koopagit-proc/src/update.rs`.
Produces: `prebuilt_installer(os, exe, bin_dir, file) -> Installer`, and a constant installer URL
per `Os`.
Test: unit tests for each `Os`, written first.

### Task 7: documentation

Deliverable: README, CHANGELOG, CONTRIBUTING and divergences describe the new flow.
Spec: "Documentation", "What the archives make easy later" (README pointer not required),
"To-dos" (CONTRIBUTING's Releasing section).
Files: `README.md`, `CHANGELOG.md`, `CONTRIBUTING.md`, `docs/divergences.md`.

## Operator to-dos

From the spec's `## To-dos`: push and merge the branch with an account that may change workflow
files; run the release workflow by hand once; publish the first release (`v0.1.0`).

## Spec coverage

Goal 1: tasks 2, 3. Goal 2: tasks 4, 5. Goal 3: task 5. Goal 4: task 1. Goal 5: task 6.
Goal 6: task 7. Goal 7: task 3. "The version": task 1. Part 1: tasks 1 and 6 (marker).
Part 2: tasks 1 (build.sh) and 2. Part 3: tasks 4, 5. Part 4: task 6. Part 5, Part 6: task 3.
Tests: each task. Documentation: task 7.
