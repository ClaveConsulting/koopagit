# Changelog

All notable changes to KoopaGit are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

No releases yet. KoopaGit is in early development and is installed by
building from source; see the [README](README.md).

### Added

- `koopagit-shell status --stdin` reads the path list from standard input,
  separated by NUL when the input contains one, else by newlines, so callers
  are not limited by the command-line length. `koopagit-shell --help` prints
  the usage.

### Changed

- Faster overlays: one overlay query runs one status per repository instead of
  one per path, and large untracked or ignored folders are no longer listed
  file by file.

[Unreleased]: https://github.com/ClaveConsulting/koopagit/commits/main
