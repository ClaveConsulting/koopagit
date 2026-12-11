# Changelog

All notable changes to KoopaGit are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- A dialog command typed in a terminal returns to the prompt at once, and
  closing the terminal leaves the dialog open. `--wait` (`/wait`) waits until
  the dialog closes, as before.

## [0.1.0] - 2026-12-11

The first release of KoopaGit, with prebuilt archives for Windows x64, macOS
(Apple silicon and Intel) and Linux x86_64 (glibc 2.35 or newer). Each archive
is listed in `SHA256SUMS`.

### Added

- Prebuilt releases. `install.sh` and `install.ps1` download and install the
  latest release when one fits the machine, and build from source otherwise
  or with `--from-source` / `-FromSource`. On Windows a prebuilt install is
  listed in Add/Remove Programs and the Start Menu.
- `koopagit update` on a prebuilt installation runs the installer with
  `--update` / `-Update`, so it updates to the latest release.
- Explorer, Finder and Nautilus show the new overlays when a KoopaGit command
  that changes the working tree ends.
- `koopagit-shell status --stdin` reads the path list from standard input,
  separated by NUL when the input contains one, else by newlines, so callers
  are not limited by the command-line length. `koopagit-shell --help` prints
  the usage.
- `koopagit-shell menu --stdin` reads the selected paths from standard input
  with the same separator rule, so a selection of any size gets a context menu.

### Changed

- Faster overlays and context menus: one overlay query runs one status per
  repository instead of one per path, and large untracked or ignored folders
  are no longer listed file by file. The context menu takes a folder's status
  from the index instead of a full recursive status, so a folder with only
  added files gets the same entries as any versioned folder.
- The First Start Wizard welcomes you to KoopaGit as "a Git client inspired by
  TortoiseGit" and no longer calls it a clone.

### Fixed

- Nautilus loads emblems in the background, one helper run per folder, so a
  slow status no longer freezes the window. Its status cache is bounded, and a
  failed or timed-out status is not retried for 30 seconds. Folders and
  selections of any size get emblems and menus.
- Finder stops a hung helper after a deadline (5 seconds for the menu, 10 for
  status), keeps a bounded status cache, sends folders and selections of any
  size on standard input, and clears a badge whose file no longer has one.

[Unreleased]: https://github.com/ClaveConsulting/koopagit/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/ClaveConsulting/koopagit/releases/tag/v0.1.0
