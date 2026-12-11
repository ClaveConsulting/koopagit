# Contributing to KoopaGit

Thanks for helping! KoopaGit is a homage to [TortoiseGit](https://tortoisegit.org/):
it takes TortoiseGit's dialogs, workflow and shell integration, and it is free to
differ from it. Most contributions make some part of KoopaGit work the way
TortoiseGit does.

## Ground rules

- **TortoiseGit is the default reference.** Dialogs, menu entries and their
  order, option names, defaults and workflows start from TortoiseGit's. When
  you're not sure how something should behave, check the
  [TortoiseGit source](https://gitlab.com/tortoisegit/tortoisegit) (the manual
  is under `doc/`) and do what it does.
- **Record every difference.** When KoopaGit differs from TortoiseGit, because
  the platform forces it or on purpose, record the difference and the reason in
  [docs/divergences.md](docs/divergences.md).
- **Discuss new features first.** For a feature TortoiseGit doesn't have, open
  an issue to discuss it before you start.
- KoopaGit uses its own name ("KoopaGit", "KoopaGitMerge") wherever TortoiseGit
  shows its name. Setting keys keep their upstream names.

## Reporting issues

- **Bugs:** use the *Bug report* template. Include your platform, `git --version`
  and the commit you built from.
- **Differences from TortoiseGit:** use the *Differs from TortoiseGit* template.
- **Security vulnerabilities:** report them privately, as described in
  [SECURITY.md](SECURITY.md). Don't open a public issue.

## Building

See the [README](README.md) for each platform's prerequisites. The minimum
supported Rust version is 1.92. To build and run the dialogs from the checkout:

```sh
cargo run -p koopagit-proc -- log
```

[docs/architecture.md](docs/architecture.md) describes the crate layout and how
the shell extensions reach the dialogs. In short:

- `koopagit-core` is the git and domain layer. It has no GUI or OS dependencies.
- Mutating git operations shell out to the `git` CLI with the same arguments
  TortoiseGit builds. Fast read-only queries use `gix`.
- Platform-specific code lives behind `cfg(target_os = ...)` in its own crate
  or module.
- Shell extensions stay thin: they query status and start the launcher.

## Before you open a pull request

All of these must pass on the workspace. CI runs them on Linux, macOS and
Windows.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

CI runs more checks when a pull request changes scripts or the integrations.
You can run them yourself:

- **Shell scripts** (any `*.sh`): `git ls-files -z '*.sh' | xargs -0 shellcheck`
- **Nautilus extension** (`integrations/nautilus/`): `ruff check integrations/nautilus`
  and `python3 -m unittest discover -s integrations/nautilus -p 'test_*.py'`
- **Windows installer** (`install.ps1`):
  `Invoke-ScriptAnalyzer -Path install.ps1 -Settings PSScriptAnalyzerSettings.psd1`
- **macOS code** (`integrations/macos/` or `target_os = "macos"` in Rust, on a Mac):
  `integrations/macos/build.sh`. CI runs the macOS clippy and test job for
  these pull requests.

Keep `main`'s history linear: rebase your branch onto the current `main` before
you open the pull request (or when asked to), and don't merge `main` into it.

## Releasing

A release is a version tag on `main`. The release workflow builds the archives
and publishes them.

1. **Try the release workflow first.** In GitHub, open **Actions → Release →
   Run workflow** on `main`. It builds the four archives, installs the Linux,
   Windows and macOS (Apple silicon) archives as a smoke test, and publishes
   nothing. Download one archive from the run to look at it.
2. **Set the version.** The version is `[workspace.package] version` in
   `Cargo.toml`, in [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
   When it changes, run `cargo build` so `Cargo.lock` follows, because the
   release builds with `--locked`. A version with a `-` (for example
   `0.2.0-rc.1`) is published as a pre-release, which the installers only
   install with `KOOPAGIT_VERSION`.
3. **Write the changelog.** In `CHANGELOG.md`, rename `## [Unreleased]` to
   `## [<version>] - <YYYY-MM-DD>`, add an empty `## [Unreleased]` above it,
   and update the links at the bottom: `[Unreleased]` compares
   `v<version>...HEAD`, and `[<version>]` points to the release tag. The
   release notes are this section, so the release fails when it is missing or
   empty.
4. **Commit on `main`, then tag and push the tag:**

   ```sh
   git tag v<version>
   git push origin v<version>
   ```

   The tag must be `v` followed by the version in `Cargo.toml`, or the
   workflow fails before it builds.
5. The workflow publishes the release with the four archives and `SHA256SUMS`
   once the builds and the install tests pass. From then on the installers and
   `koopagit update` install it.

## License

KoopaGit is licensed under the [GNU General Public License v3.0 or later](LICENSE).
By contributing, you agree that your contributions are licensed under the same
terms.

Everyone taking part in the project is expected to follow the
[Code of Conduct](CODE_OF_CONDUCT.md).
