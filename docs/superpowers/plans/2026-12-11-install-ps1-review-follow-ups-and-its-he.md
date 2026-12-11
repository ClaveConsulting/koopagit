# install.ps1 review follow-ups and Pester tests in CI: task plan

## Goal

Fix the three minor findings from Task 5's review of install.ps1 (pause once, stop an
uninstall that cannot elevate before it removes anything) and run Pester tests of the
installer's helpers in the `powershell` CI job.

## Spec

`docs/superpowers/specs/2026-12-11-install-ps1-review-follow-ups-and-its-he-design.md`
(Fix 1, Fix 2, Fix 3, Workflow files, Other files, Decisions 1 to 9).

## Drift

None found. The tree matches the spec: `Get-ForwardedArguments`, `Invoke-Uninstall`,
`Invoke-Elevated` and `Get-InstallerPath` are as described, and the CI `changes` case lists
`install.ps1 | PSScriptAnalyzerSettings.psd1`. Pester 5.9.2 and PSScriptAnalyzer 1.25.0 install
on the build machine under pwsh 7.5.

## Global constraints

- `install.ps1` and `scripts/install.Tests.ps1` hold only ASCII and use CRLF in the working tree.
- `install.ps1` runs under Windows PowerShell 5.1: no pwsh-only syntax, no `$IsWindows`.
- No change to the rules of `PSScriptAnalyzerSettings.psd1`; both files must pass it.
- Pester 5 only (`5.7.1` to `5.999.999`). Tests load helpers from install.ps1's AST, so the
  script's main part never runs.
- The two Windows-path tests use `-Skip:([IO.Path]::DirectorySeparatorChar -ne '\')`.
- No network in tests: the two github.com `Find-Release` tests are dropped.
- Test code sets helper-read variables in script scope (`$script:ReleasesUrl`).
- GitHub refuses autopilot's push of workflow changes: the to-do goes in the outcome.

## File list

- `install.ps1`: `Get-ForwardedArguments` skips `PauseAtEnd`; `Invoke-Uninstall` decides
  `$needAdmin` first and stops when no installer file exists to elevate.
- `scripts/install.Tests.ps1` (new): Pester 5 tests of the helpers and of `Invoke-Uninstall`.
- `.github/workflows/ci.yml`: `*.ps1 | *.psd1` pattern, analyzer runs on both files, new
  `Pester` step.
- `CONTRIBUTING.md`: the Windows installer bullet lists the three checks.
- `PSScriptAnalyzerSettings.psd1`: first comment line names both files.

## Tasks

### Task 1: the Pester file and the pause-once fix

Deliverable: `scripts/install.Tests.ps1` with the scratch tests adapted as the spec says, new
fix 1 tests that fail first, and `Get-ForwardedArguments` leaving out `PauseAtEnd`.
Spec sections: Fix 1, Fix 3 "The test file" (except the `Invoke-Uninstall` Describe).
Files: `install.ps1`, `scripts/install.Tests.ps1`.
Produces: the test file's `BeforeAll` loader, with a helper-name list that task 2 extends by
`Invoke-Uninstall`.

### Task 2: an uninstall with no installer to elevate stops first

Deliverable: `Invoke-Uninstall` computes `$needAdmin` after the "not installed" check and calls
`Fail` with the spec's message before it lists, asks or removes, when it needs admin rights,
is not admin and `Get-InstallerPath` is not a file. Four tests in `Describe 'Invoke-Uninstall'`
(stops first; goes on with an installer; goes on as administrator; no elevation, no stop),
written first and seen to fail for the first one.
Spec sections: Fix 2, Fix 3 tests for fix 2.
Files: `install.ps1`, `scripts/install.Tests.ps1`.
Produces: nothing for later tasks.

### Task 3: CI, contributing notes and analyzer settings

Deliverable: the `changes` pattern, the analyzer step over both files, the `Pester` step,
the CONTRIBUTING bullet and the settings comment. Checked here by running the analyzer on both
files, `Invoke-Pester` on the test file, and a YAML parse of ci.yml.
Spec sections: Workflow files, Other files, Pester version, Verification.
Files: `.github/workflows/ci.yml`, `CONTRIBUTING.md`, `PSScriptAnalyzerSettings.psd1`.
Produces: nothing for later tasks.

## Spec walk

Fix 1 is task 1. Fix 2 is task 2. Fix 3's test file is tasks 1 and 2, its CI wiring and
Pester version are task 3. Workflow files and Other files are task 3. Verification runs at the
end. To-dos go in the outcome.
