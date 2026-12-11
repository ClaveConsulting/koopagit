# install.ps1: review follow-ups and its helper tests in CI

Issue: #161

## Goal

The three minor findings from the final review of Task 5 of
`docs/superpowers/plans/2026-12-11-releases-prebuilt-binaries-from-a-releas.md` (landed in
0a2fab2) are fixed:

1. A run that downloads a release and has `-PauseAtEnd` waits for Enter once, not twice.
2. An uninstall that needs administrator rights, started without an installer file (the README's
   `& ([scriptblock]::Create((irm .../install.ps1))) -Uninstall`), stops before it asks or removes
   anything when no `install.ps1` exists to run elevated. It says what to do instead.
3. install.ps1's helpers have Pester tests, and the `powershell` CI job runs them.

Nothing else in the installer's behaviour changes. `install.ps1` stays ASCII, keeps CRLF line
endings (`.gitattributes`: `*.ps1 text eol=crlf`) and runs under Windows PowerShell 5.1.

## Fix 1: `-PauseAtEnd` waits once

Today `Install-Downloaded` starts the archive's `install.ps1` with
`Get-ForwardedArguments $PSBoundParametersAtStart`. That includes `-PauseAtEnd`, so the archive's
installer waits for Enter, and then the downloading run waits again at the end of the script.

`Get-ForwardedArguments` leaves out `PauseAtEnd` (Decision 1). Its comment says so: the run that
downloads waits once at its own end, after the archive's installer has exited. That run is the
one whose window closes, and it also waits when the archive's installer fails or the download
fails. `$PSBoundParametersAtStart` itself does not change.

## Fix 2: an uninstall with no installer to elevate stops first

Today `Invoke-Uninstall` shows what it will remove, asks, removes the current user's Explorer
registration, and only then decides whether it needs administrator rights. `Invoke-Elevated`
then copies `Get-InstallerPath` to `%TEMP%`. Under `irm`, `$PSCommandPath` is empty, and
`Get-InstallerPath` returns `<dest>\install.ps1` when it exists, else `<src>\install.ps1`. When
neither exists, `Copy-Item` fails with "Cannot find path ...", after the user's Explorer
registration is already gone.

The change, all in `Invoke-Uninstall` (Decision 2):

- The `$needAdmin` expression moves up, unchanged, to just after the "KoopaGit is not installed
  in ..." check and before the list of what will be removed. It still reads
  `(Test-MachineRegistered) -or ($entries -contains 'machine') -or ((Test-Path $script:Dest) -and -not (Test-Writable $script:Dest))`.
  None of its parts depends on the steps it now runs before.
- Right after it: when `$needAdmin` is true and `Test-Admin` is false, the installer that
  `Invoke-Elevated` would run is `Get-InstallerPath`. When that is not a file
  (`Test-Path -LiteralPath <path> -PathType Leaf` is false), `Invoke-Uninstall` calls `Fail` with
  the message below. Nothing is shown as a list, nothing is asked, and nothing is removed.
- When `Test-Admin` is true, `Invoke-Elevated` runs the step inline and needs no installer file,
  so there is no stop.
- The rest of `Invoke-Uninstall` uses the moved `$needAdmin` as before. `Invoke-Elevated` does
  not change.

The message (Decision 3), one line through `Fail`, so the main `catch` prints it as
`  error: <message>`:

```
cannot remove KoopaGit from <dest>: it needs administrator rights, and this run has no installer file to run as administrator. Run <dest>\install.ps1 -Uninstall, or uninstall KoopaGit in Settings > Apps. If neither is there, save the installer with `irm https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.ps1 -OutFile install.ps1` and run `.\install.ps1 -Uninstall -Dest "<dest>"`.
```

`<dest>` is `$script:Dest`. The text uses `>`, not an arrow, because the file stays ASCII.
In the PowerShell source, the backticks in the message are escaped (or the string is built so
that they print), so the printed line reads as above.

## Fix 3: Pester tests in CI

### The test file

`scripts/install.Tests.ps1` (Decision 4), ASCII, CRLF through `.gitattributes`. It starts from
the scratch file in the issue, with these changes:

- The first line of `BeforeAll` is `$script:Path = Join-Path $PSScriptRoot '../install.ps1'`.
- The helpers are loaded from install.ps1's AST, as in the scratch file, so the script's main
  part never runs. The list of names gains `Invoke-Uninstall`.
- The two `Find-Release` tests that ask github.com (`cli/cli` and `octocat/Hello-World`) are
  dropped (Decision 5). The `KOOPAGIT_VERSION` test and the `https://invalid.invalid` test stay.
- The `Resolve-InstallFolder` tests use Windows paths (Decision 6):
  `D:\Apps\KoopaGit\` gives `D:\Apps\KoopaGit`, `D:\` stays `D:\`, and a relative `kg` gives
  `Join-Path ([IO.Directory]::GetCurrentDirectory()) 'kg'`. The two Windows-path tests carry
  `-Skip:([IO.Path]::DirectorySeparatorChar -ne '\')`, so the file also passes under pwsh on
  macOS and Linux. (`$IsWindows` is not used: it does not exist in Windows PowerShell 5.1.)
- Test code that sets a variable a helper reads (`$ReleasesUrl`) sets it in script scope
  (`$script:ReleasesUrl`), so PSScriptAnalyzer does not report an unused variable.

New tests for fix 1, in `Describe 'Get-ForwardedArguments'`:

- `Get-ForwardedArguments @{ PauseAtEnd = [switch]$true; Yes = [switch]$true }` gives `@('-Yes')`.
- `Get-ForwardedArguments @{ PauseAtEnd = [switch]$true }` gives nothing.

New tests for fix 2, in `Describe 'Invoke-Uninstall'`. `Invoke-Uninstall` is loaded from the AST.
Each function it calls is a stub defined in the test file and then mocked: `Show-Screen`, `Info`,
`Note`, `Title`, `Ok`, `Warn`, `Get-InstalledDest`, `Resolve-InstallFolder` (returns its
argument), `Get-RegisteredDest`, `Get-KoopaGitFiles` (returns one file), `Test-ExplorerRegistered`,
`Test-MachineRegistered`, `Test-Writable`, `Test-Admin`, `Get-InstallerPath`, `Select-Menu`
(returns 1), `Unregister-Explorer`, `Restart-Explorer`, `Invoke-Elevated`, `Uninstall-Files`,
`Unregister-Installation`, `Remove-UserPath`. `$LogDir`, `$env:APPDATA` and `$env:LOCALAPPDATA`
point into a fresh temporary folder, removed after each test. `$DestGiven` is true and `$Dest` is
a folder in it.

- **Stops first.** `Test-MachineRegistered` is true, `Test-Admin` is false, `Get-InstallerPath`
  returns a path that does not exist. `Invoke-Uninstall` throws a message that contains
  `<dest>\install.ps1 -Uninstall`, `Settings > Apps` and `-OutFile install.ps1`.
  `Select-Menu`, `Unregister-Explorer`, `Invoke-Elevated`, `Uninstall-Files` and
  `Unregister-Installation` are called 0 times.
- **Goes on with an installer.** The same, but `Get-InstallerPath` returns a file that exists.
  `Invoke-Uninstall` does not throw, and `Invoke-Elevated` is called once with `'uninstall'`.
- **Goes on as administrator.** The same as "Stops first", but `Test-Admin` is true.
  `Invoke-Uninstall` does not throw, and `Invoke-Elevated` is called once.
- **No elevation, no stop.** `Test-MachineRegistered` is false, no entry is `machine`, and
  `Test-Writable` is true, with a missing installer path. `Invoke-Uninstall` does not throw,
  `Uninstall-Files` is called once and `Invoke-Elevated` 0 times.

The whole file passes PSScriptAnalyzer with `PSScriptAnalyzerSettings.psd1`, unchanged in its
rules (Decision 7). A finding in the test file is fixed in the test code: for example, a stub's
unused parameter is dropped or used. Where a stub must keep a parameter it does not use, a
`[Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSReviewUnusedParameter', '')]` on that
stub alone is allowed. The settings file's first comment line names both files.

### Pester version

The CI step installs the newest Pester 5 (Decision 8):
`Install-Module Pester -MinimumVersion 5.7.1 -MaximumVersion 5.999.999 -Scope CurrentUser -Force -SkipPublisherCheck`,
then `Import-Module Pester -MinimumVersion 5.7.1 -MaximumVersion 5.999.999`. The test file works
with Pester 5. Its `Uninstall-Files` mocks (a default `Remove-Item` mock that calls the real
command, plus a filtered one) work there as written.

## Workflow files

`.github/workflows/ci.yml`. GitHub refuses autopilot's push of changes to workflow files, so a
person pushes and lands this branch after the build.

- **`changes` job.** The case that sets `scripts=true` becomes
  `*.sh | *.ps1 | *.psd1) scripts=true ;;` (Decision 9). It catches `install.ps1`,
  `scripts/install.Tests.ps1` and `PSScriptAnalyzerSettings.psd1`. The comment above it stays
  true as written.
- **`powershell` job, step `PSScriptAnalyzer`.** It analyzes `install.ps1` and
  `scripts/install.Tests.ps1`, each with `-Settings PSScriptAnalyzerSettings.psd1`, and collects
  the findings of both into one list. It prints `ScriptName`, `RuleName`, `Severity`, `Line` and
  `Message` of each, and fails when the list is not empty, as today.
- **`powershell` job, new step `Pester`**, right after `PSScriptAnalyzer` and before the Rust
  toolchain step. Under `pwsh`, the job's default shell:

  ```powershell
  Install-Module Pester -MinimumVersion 5.7.1 -MaximumVersion 5.999.999 -Scope CurrentUser -Force -SkipPublisherCheck
  Import-Module Pester -MinimumVersion 5.7.1 -MaximumVersion 5.999.999
  $config = New-PesterConfiguration
  $config.Run.Path = 'scripts/install.Tests.ps1'
  $config.Run.Exit = $true
  $config.Output.Verbosity = 'Detailed'
  Invoke-Pester -Configuration $config
  ```

  `Run.Exit` makes the step exit non-zero when a test, a block or the file fails.

## Other files

- `CONTRIBUTING.md`: the **Windows installer** bullet becomes
  "(`install.ps1`, `scripts/install.Tests.ps1`)" and lists both checks:
  `Invoke-ScriptAnalyzer -Path install.ps1 -Settings PSScriptAnalyzerSettings.psd1`, the same for
  `scripts/install.Tests.ps1`, and `Invoke-Pester scripts/install.Tests.ps1` (Pester 5).
- `PSScriptAnalyzerSettings.psd1`: only its first comment line, as above.

## Verification

- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and
  `cargo test --workspace --locked` pass (no Rust changes).
- On the build machine, under pwsh 7 with Pester 5 installed for the current user:
  `Invoke-Pester scripts/install.Tests.ps1` passes, with only the Windows-path tests skipped
  off Windows. The new fix 1 and fix 2 tests fail when the fixes are taken out again.
- `Invoke-ScriptAnalyzer` with `PSScriptAnalyzerSettings.psd1` finds nothing in either file, on
  the build machine when PSScriptAnalyzer installs there.
- `install.ps1` and `scripts/install.Tests.ps1` hold only ASCII bytes and are CRLF in the
  working tree.
- The pull request's `powershell` job runs the `Pester` step on Windows and passes.

## Out of scope

- Running the tests under Windows PowerShell 5.1 as well. The issue asks for one run after
  PSScriptAnalyzer, and the job's shell is pwsh.
- Tests of the installer's screens, downloads, registry writes or elevation.
- Any other change to `Invoke-Elevated`, `Get-InstallerPath` or the install path.

## To-dos

- **Push and land the branch.** Who: the owner (an account allowed to push workflow changes).
  When: before the merge. What does not work until then: GitHub refuses autopilot's push of the
  `.github/workflows/ci.yml` change, so the branch with the CI change does not reach GitHub, and
  the Pester tests do not run in CI.

## Decisions

### Decision 1: Where is `-PauseAtEnd` left out?

- **In `Get-ForwardedArguments`.** Its only caller is `Install-Downloaded`, and the rule is then
  testable as a pure function.
- **In `Install-Downloaded`, on a copy of `$PSBoundParametersAtStart`.** Keeps the helper
  generic, but the rule needs a test of the download path to check.

**Recommended:** in `Get-ForwardedArguments`.
**Chosen:** in `Get-ForwardedArguments`.
**Why:** the helper exists only to build the archive installer's arguments, and a unit test
pins the rule.

### Decision 2: Where does the uninstall stop?

- **In `Invoke-Uninstall`, before the list and the question.** Nothing is asked that cannot be
  done, and nothing is removed.
- **In `Invoke-Uninstall`, after the question, before `Unregister-Explorer`.** Nothing is
  removed, but the person first answers a question for nothing.
- **In `Invoke-Elevated`, before `Copy-Item`.** The user's Explorer registration is already gone
  by then, which is the fault the issue names.

**Recommended:** before the list and the question.
**Chosen:** before the list and the question.
**Why:** the whole decision rests on checks that read state only, so it can be made before any
screen asks anything.

### Decision 3: What does the message tell the person?

- **The issue's two ways only.** Run `<dest>\install.ps1 -Uninstall`, or Settings > Apps.
- **The issue's two ways, and a way that always works.** Adds saving the installer with
  `irm ... -OutFile install.ps1` and running `.\install.ps1 -Uninstall -Dest "<dest>"`.

**Recommended:** the issue's two ways, and a way that always works.
**Chosen:** the issue's two ways, and a way that always works.
**Why:** the stop happens exactly when `<dest>\install.ps1` is missing, and the Settings > Apps
entry runs that same file, so the two ways alone can both be dead ends.

### Decision 4: Where does the test file live?

- **`scripts/install.Tests.ps1`.** Beside the other script tooling, with `*.Tests.ps1`, the name
  Pester finds by default.
- **`install.Tests.ps1` at the root.** Next to install.ps1, but adds a file to the root.

**Recommended:** `scripts/install.Tests.ps1`.
**Chosen:** `scripts/install.Tests.ps1`.
**Why:** the issue proposes it, and `scripts/` already holds `test-release-notes.sh`.

### Decision 5: Do the `Find-Release` tests that ask github.com stay?

- **Drop the two.** The CI run needs no network for the tests.
- **Keep them.** They check GitHub's real redirect, but depend on two other projects' releases
  and on the network.

**Recommended:** drop the two.
**Chosen:** drop the two.
**Why:** `Get-ReleaseFromLocation` tests already cover reading the redirect, and a test that
fails when `octocat/Hello-World` publishes a release would fail for no fault of ours.

### Decision 6: How do the path tests treat the platform?

- **Windows paths, skipped off Windows.** CI tests what the installer runs on, and a developer
  on macOS or Linux can still run the file.
- **Windows paths, no skip.** The file fails off Windows.

**Recommended:** Windows paths, skipped off Windows.
**Chosen:** Windows paths, skipped off Windows.
**Why:** the build machine and some contributors are not on Windows, and only these two tests
depend on Windows path rules.

### Decision 7: Does PSScriptAnalyzer check the test file?

- **Yes, with the same settings.** One standard for every PowerShell file in the repository.
- **No.** Test files are free of the rules, but drift from them.

**Recommended:** yes, with the same settings.
**Chosen:** yes, with the same settings.
**Why:** the findings the test file could raise are few and fixed in a line each.

### Decision 8: Which Pester runs in CI?

- **The newest Pester 5, installed by the step.** A new major version cannot change matchers or
  mocks under CI without a change here.
- **Whatever Pester the runner image has.** No install time, but the version moves with the
  image.
- **The newest Pester, any major.** Always current, with the same risk.

**Recommended:** the newest Pester 5, installed by the step.
**Chosen:** the newest Pester 5, installed by the step.
**Why:** Pester 5 is the stable major, runs on pwsh 7 and Windows PowerShell 5.1, and pinning the
major keeps a red CI run tied to a change in this repository.

### Decision 9: Which changes start the `shell` and `powershell` jobs?

- **`*.sh | *.ps1 | *.psd1`.** Any PowerShell file, now and later.
- **The three file names.** Exact, but the next PowerShell file needs a CI change.

**Recommended:** `*.sh | *.ps1 | *.psd1`.
**Chosen:** `*.sh | *.ps1 | *.psd1`.
**Why:** the repository's only PowerShell files are the installer, its tests and its settings,
and the pattern keeps that true without another edit.
