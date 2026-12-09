# CI: compile the Finder extension, run both installers, lint the Nautilus script, run macOS on pull requests that touch it

## Goal

CI builds the macOS bundle, lints and tests the Nautilus script, lints and checks both installers, and runs the macOS job on pull requests that change macOS code.

## Spec

`docs/superpowers/specs/2026-12-09-ci-compile-the-finder-extension-run-both-design.md`. Issue #76.

## Drift

- The spec says "this Mac" for the local checks. This machine is Linux, and it has no shellcheck, ruff or pwsh. The build runs them through Docker images (`koalaman/shellcheck`, a Python image with ruff, the PowerShell image with PSScriptAnalyzer). If an image cannot be pulled, the check is recorded as not run.
- The spec's Windows check uses the target `x86_64-pc-windows-msvc`. If it is not installed here, the build adds it, or falls back to another Windows target.
- Autopilot cannot push `.github/workflows/` changes. The workflow edits are committed on the branch, and a person pushes them (spec To-dos).

## Global constraints

- Rust caches are saved only from `main`: `save-if: ${{ github.ref == 'refs/heads/main' }}`.
- The macOS job is named `clippy + test (macos-latest)`, with `shared-key: macos`.
- The change detector uses no third-party action. It uses `fetch-depth: 2` and `git diff --name-only HEAD^1 HEAD` on pull requests.
- `install.ps1` and `PSScriptAnalyzerSettings.psd1` stay ASCII.
- Script and installer behaviour does not change. Lint fixes only.
- Unix hook behaviour does not change. Only the Windows branch of `run` changes.
- Product name stays "KoopaGit"; identifiers stay lowercase `koopagit`.
- Each task ends with `cargo fmt --check`, clippy with `-D warnings`, and `cargo test` passing.

## File list

- `crates/koopagit-core/src/hooks.rs`: Windows hook start with `cmd /S /C` and `raw_arg`; Windows counterparts of the two hook tests.
- `crates/koopagit-core/src/settings.rs`: comment on why the permissions test has no Windows counterpart.
- `integrations/nautilus/test_koopagit_nautilus.py` (new): unittest file with fake `gi` and a fake helper script.
- `integrations/nautilus/koopagit_nautilus.py`: ruff fixes only, if any.
- `install.sh`, `integrations/macos/build.sh`, `integrations/macos/install.sh`, `integrations/nautilus/install.sh`, `assets/logo/render.sh`: shellcheck fixes only, if any.
- `PSScriptAnalyzerSettings.psd1` (new): severity and the named rule exclusions, each with a reason.
- `install.ps1`: PSScriptAnalyzer fixes only, if any.
- `.github/workflows/ci.yml`: jobs `changes`, `macos`, `nautilus`, `shell`, `powershell`.
- `.github/workflows/macos-nightly.yml`: shared cache key, build and installer-check steps.
- `CONTRIBUTING.md`: list of the extra checks and their commands.

## Tasks

### Task 1: Hooks and tests on Windows

Deliverable: the two hook tests have Windows counterparts, `run` starts hooks on Windows through `cmd /S /C` with a raw argument, and the settings test says why it has none. Implements spec section "The `#[cfg(unix)]` tests". Files: `hooks.rs`, `settings.rs`. Produces no new interfaces. The Windows code is checked with clippy for a Windows target, since the tests cannot run here.

### Task 2: The Nautilus script, linted and tested

Deliverable: a unittest file for the helpers with a fake `gi` and a fake helper, and a script that passes ruff and byte-compiling. Implements spec section "The Nautilus job" (the file and the ruff fixes). Files: the test file and, if ruff finds anything, `koopagit_nautilus.py`. Run with `python3 -m unittest discover -s integrations/nautilus -p 'test_*.py'`.

### Task 3: The installers and scripts pass their linters

Deliverable: every tracked `*.sh` file passes shellcheck, `install.ps1` passes PSScriptAnalyzer with the new settings file. Implements spec sections "The shell job" and "The PowerShell job" (the file changes, not the jobs). Files: the five shell scripts, `PSScriptAnalyzerSettings.psd1`, `install.ps1`. Behaviour does not change. Also run `./install.sh --check` here to see it reach the end.

### Task 4: The workflows and the contributor docs

Deliverable: the CI jobs, the nightly additions and the CONTRIBUTING list. Implements "The change detector", "The macOS job", "The Nautilus job", "The shell job", "The PowerShell job" and "Documentation". Files: both workflow files and `CONTRIBUTING.md`. The change detector script is run here against sample change lists to check its outputs. The YAML is parsed to check it is valid.

## Spec coverage

Goal 1 and 4: task 4 (macOS job, nightly). Goal 2: tasks 2 and 4. Goal 3: tasks 3 and 4. Goal 5 and Decision 9: task 1. Decisions 1 to 4: task 4. Decisions 5 to 7: tasks 3 and 4. Decision 8: task 2. To-dos: reported in the outcome.
