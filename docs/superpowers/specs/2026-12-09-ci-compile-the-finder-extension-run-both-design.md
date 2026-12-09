# CI: compile the Finder extension, run both installers, lint the Nautilus script, run macOS on pull requests that touch it

Issue: #76

## Goal

CI covers the parts of the repository it does not touch today:

1. The Swift host app and the Finder Sync extension are compiled by `integrations/macos/build.sh`.
   This runs in the macOS nightly, and on pull requests that change macOS code.
2. `integrations/nautilus/koopagit_nautilus.py` is linted with ruff and byte-compiled. A small
   `unittest` file tests its helpers without Nautilus.
3. Every tracked `*.sh` file passes shellcheck. `install.ps1` passes PSScriptAnalyzer. Each
   installer's check mode (`./install.sh --check`, `.\install.ps1 -Check`) runs once on its
   platform and must exit 0.
4. Pull requests that change macOS code run the macOS clippy + test job, not only the nightly.
5. The three `#[cfg(unix)]`-only tests in `koopagit-core` get a Windows counterpart, or a comment
   that says why none is possible.

A normal pull request (no macOS code, no scripts, no Nautilus file) gains one short job, the change
detector, of about 10 seconds. It runs in parallel with the existing jobs. Every other new job is
skipped. The cache rules from #16 stay: Rust caches are saved only from `main`.

## Workflow files

- `.github/workflows/ci.yml`: add the jobs `changes`, `macos`, `nautilus`, `shell` and
  `powershell` (described below). The jobs `fmt`, `check` and `msrv` do not change.
- `.github/workflows/macos-nightly.yml`: the `check` job gets the steps "Build KoopaGit.app" and
  "Installer check", and its rust-cache step gets `shared-key: macos` and the main-only `save-if`.

GitHub refuses autopilot's push of changes to workflow files. A person pushes and lands the
branch after the build.

## Design

### The change detector (`changes` job in `ci.yml`)

An `ubuntu-latest` job with a shell step. It sets three outputs: `macos`, `nautilus` and
`scripts`, each `true` or `false`.

- **On a push to `main`:** `nautilus` and `scripts` are `true`. `macos` is `false`, because the
  macOS nightly already runs for each change on `main`.
- **On a pull request:** the step checks out with `fetch-depth: 2`. The checked-out commit is
  GitHub's merge commit, so `git diff --name-only HEAD^1 HEAD` lists exactly the pull request's
  changes against its base. From that list:
  - `macos` is `true` when a changed path is under `integrations/macos/`, or a changed `*.rs`
    file that still exists contains the text `target_os = "macos"`
    (`git grep -l -F 'target_os = "macos"' HEAD -- <changed .rs files>`). This catches both
    `#[cfg(target_os = "macos")]` and `cfg!(target_os = "macos")`.
  - `nautilus` is `true` when a changed path is under `integrations/nautilus/`.
  - `scripts` is `true` when a changed path ends in `.sh`, or is `install.ps1` or
    `PSScriptAnalyzerSettings.psd1`.
  - All three are `true` when a changed path is under `.github/workflows/`, so a pull request
    that edits CI runs every job it might break.

The step prints the changed files and each output, so a person can see why a job ran or was
skipped. It uses no third-party action: the macOS rule reads file contents, which a path filter
cannot do.

### The macOS job (`macos` in `ci.yml`)

Runs on `macos-latest` when `needs.changes.outputs.macos == 'true'`. Its name is
`clippy + test (macos-latest)`, the same as the nightly job's. Its steps, in order:

1. Checkout, `dtolnay/rust-toolchain@stable` with `clippy`.
2. `Swatinem/rust-cache@v2` with `shared-key: macos` and
   `save-if: ${{ github.ref == 'refs/heads/main' }}`. The nightly job uses the same key and saves
   from `main`, so a pull request starts from the nightly's cache.
3. "Configure git identity", the same three `git config --global` lines as the other jobs.
4. `cargo clippy --workspace --all-targets --locked -- -D warnings`
5. `cargo test --workspace --locked --no-fail-fast`
6. "Build KoopaGit.app": `integrations/macos/build.sh`. This builds the four Rust binaries in
   release mode, compiles both Swift targets with `swiftc`, assembles the bundle and signs it
   ad hoc. Then `codesign --verify --deep --strict target/macos/KoopaGit.app` checks the result.
7. "Installer check": `./install.sh --check`. It must exit 0: the runner has the Xcode
   command-line tools, git and Rust. The git identity and the missing install are not blocking.

The macos-nightly `check` job gets steps 6 and 7 after its test step, and the same rust-cache
inputs as step 2. The nightly's change detection does not change.

### The Nautilus job (`nautilus` in `ci.yml`)

Runs on `ubuntu-latest` when `needs.changes.outputs.nautilus == 'true'`. It uses the runner's
`python3`, with no setup action. Steps:

1. `pipx run ruff check integrations/nautilus` with ruff's default rules (pyflakes and the
   pycodestyle error rules). No ruff configuration file is added.
2. `python3 -m py_compile integrations/nautilus/koopagit_nautilus.py`
3. `python3 -m unittest discover -s integrations/nautilus -p 'test_*.py' -v`

The new file `integrations/nautilus/test_koopagit_nautilus.py` uses only the standard library.
Before it imports the extension, it puts a fake `gi` package into `sys.modules`. The fake
`gi.repository` has `GObject.GObject`, `Nautilus.MenuProvider` and `Nautilus.InfoProvider` as
plain classes. `Nautilus.MenuItem` and `Nautilus.Menu` record their arguments, appended items,
submenus and `connect` calls. The test sets `KOOPAGIT_SHELL` to a fake helper before the import:
an executable shell script in a temporary folder that prints fixed output. The tests:

- `_local_path` returns the path of a `file://` URI. It returns `None` for an `sftp://` URI. A
  percent-encoded byte that is not UTF-8 (`%FF`) comes back as the same string `os.fsdecode`
  gives for those bytes.
- `_dir_status` parses the helper's NUL-separated `<overlay>\t<path>` records into a dictionary,
  leaves out `.git`, and returns the cached result within `STATUS_TTL`.
- `_run` returns `None` when the helper exits with a non-zero code.
- `update_file_info` adds the emblem that `EMBLEMS` names for the path's overlay, and adds none
  for an unknown overlay.
- `_menu` builds the top items and one "KoopaGit" submenu from the helper's JSON, and skips
  separators. It returns an empty list when the helper prints text that is not JSON.

`integrations/nautilus/install.sh` copies only `koopagit_nautilus.py`, so the test file is not
installed. The build first runs ruff and the tests on this Mac. Findings ruff reports in
`koopagit_nautilus.py` are fixed in the file without changing its behaviour.

### The shell job (`shell` in `ci.yml`)

Runs on `ubuntu-latest` when `needs.changes.outputs.scripts == 'true'`. Steps:

1. `git ls-files -z '*.sh' | xargs -0 shellcheck`, with the runner's shellcheck and its default
   severity. Today this covers `install.sh`, `integrations/macos/build.sh`,
   `integrations/macos/install.sh`, `integrations/nautilus/install.sh` and `assets/logo/render.sh`.
2. Install the packages `./install.sh` needs on Ubuntu:
   `sudo apt-get update && sudo apt-get install -y build-essential pkg-config libfontconfig-dev
   libxkbcommon0 libxkbcommon-x11-0 libx11-6 libx11-xcb1 libxcursor1 libxrandr2 libxi6
   libwayland-client0 libwayland-cursor0 libwayland-egl1 libegl1 libgl1`. This is the same list
   the installer's `linux_packages` gives for apt without Nautilus. A comment says so, so the two
   lists are kept together.
3. `dtolnay/rust-toolchain@stable`, so the Rust version check does not depend on the runner image.
4. `./install.sh --check`. It must exit 0. Nautilus is not installed, and the installer treats
   that as optional.

The build runs shellcheck on this Mac through Docker (`koalaman/shellcheck:stable`) and fixes
what it reports. A finding that is intended gets a `# shellcheck disable=SCxxxx # <reason>`
comment on the line, in the style `install.sh` already uses. The scripts' behaviour does not
change.

### The PowerShell job (`powershell` in `ci.yml`)

Runs on `windows-latest` when `needs.changes.outputs.scripts == 'true'`, with `shell: pwsh`.
Steps:

1. Install PSScriptAnalyzer when the runner lacks it
   (`Install-Module PSScriptAnalyzer -Scope CurrentUser -Force`).
2. `Invoke-ScriptAnalyzer -Path install.ps1 -Settings PSScriptAnalyzerSettings.psd1`. The step
   prints every finding and fails when there is at least one.
3. `dtolnay/rust-toolchain@stable`.
4. `.\install.ps1 -Check`. It must exit 0. The runner has Git, the Visual Studio C++ build tools
   and Rust with the MSVC host. winget, the git identity and the source are not blocking.

The new file `PSScriptAnalyzerSettings.psd1`, at the repository root, sets `Severity` to
`Error` and `Warning`. It may exclude only rules about the wizard's style, each with a comment
that gives the reason:

- `PSAvoidUsingWriteHost`: the wizard draws its screens on the console on purpose.
- `PSUseApprovedVerbs` and `PSUseSingularNouns`: the short helper names (`Pass`, `Bad`, `Need`,
  `Is-Missing`) keep the check code readable, and nothing imports them.
- `PSUseShouldProcessForStateChangingFunctions`: the wizard asks before each change itself.

Any other finding is fixed in `install.ps1`, without changing what the script does. The file
stays ASCII. The build runs PSScriptAnalyzer on this Mac with `pwsh`, which is installed here.

### The `#[cfg(unix)]` tests

- **`hooks.rs`, `commit_hook_can_rewrite_message` and
  `rebase_hook_gets_upstream_branch_error_file_and_cwd`:** each gets a `#[cfg(windows)]`
  counterpart. The counterpart writes a `.cmd` script into the test's temporary folder and sets
  the hook's command to that script's path in quotes. The script does what the Unix command
  does. The commit script reads the message file (argument 2) and writes `[checked] <message>`
  back to it. A second script ends with `exit /b 3`. The rebase script checks that argument 3 is
  a file, prints `<arg 1>|<arg 2>|<arg 4>` without quotes to stderr, and exits with 1. The
  assertions are the same as in the Unix tests; the stderr text is trimmed before it is compared.
- **The hook runner on Windows.** Today `run` passes the command line to `cmd /C` as one
  argument. Rust's standard library quotes that argument for the C runtime and turns each `"` into
  `\"`, which `cmd` does not understand. So each quoted argument a hook gets on Windows starts
  with a stray backslash, and the new tests would fail. The fix: on Windows, `run` builds the
  child with `Command::new("cmd")`, `.arg("/S")`, `.arg("/C")` and then
  `std::os::windows::process::CommandExt::raw_arg(format!("\"{cmd}\""))`. With `/S`, `cmd` strips
  exactly the outer quotes and runs the rest as written, which is the command line TortoiseGit
  hands to `CreateProcess`. The Windows branch sits behind `#[cfg(windows)]`. The Unix branch
  does not change.
- **`settings.rs`, `saving_keeps_the_file_permissions`:** no Windows counterpart. The test gets a
  comment that says why: Windows has no mode bits. `std::fs::Permissions` there holds only the
  read-only flag, and access to the file comes from the folder's inherited ACL, which the save
  keeps without copying anything.

The build cannot run Windows tests on this Mac. It checks the Windows code with
`cargo clippy -p koopagit-core --target x86_64-pc-windows-msvc --all-targets --locked -- -D warnings`
(the target is installed here). CI's Windows `clippy + test` job is the final check after the
push.

### Documentation

`CONTRIBUTING.md`, in "Before you open a pull request", gets a short list after the cargo
commands. It says which extra checks CI runs when scripts or the integrations change, with the
command for each: shellcheck, ruff with the Nautilus tests, PSScriptAnalyzer, and
`integrations/macos/build.sh`.

## Out of scope

- A `--release` build of the whole workspace. The release-workflow item adds it.
- Running Nautilus itself, or loading the Finder extension in Finder. CI compiles and signs the
  bundle. It does not register the extension.
- `./install.sh --yes` or a full install on a runner. Only the check mode runs.

## To-dos

- Push the branch and merge its pull request. Who: owner. Due: before the merge, after the
  build. Autopilot cannot push changes to `.github/workflows/`, so until then none of the new
  jobs run.

## Decisions

### Decision 1: How does a pull request decide whether the extra jobs run?

- **A `changes` job with a shell step over `git diff`.** It can read file contents, so it finds
  `target_os = "macos"` in any Rust file.
- **A path-filter action (`dorny/paths-filter`).** Matches paths only. The macOS rule would need
  a hand-kept list of files with macOS code; ten files have it today.
- **`paths:` on separate workflows.** Same limit, and one workflow per job.

**Recommended:** a `changes` job with a shell step.
**Chosen:** a `changes` job with a shell step.
**Why:** the issue asks for "`cfg(target_os = "macos")` modules", and that code is spread through
ten files in three crates. Only a content check finds new ones without upkeep.

### Decision 2: How is the Finder extension built in CI?

- **Run `integrations/macos/build.sh` as it is, in the macOS job after the tests.** It builds the
  four binaries in release mode, so the job takes longer.
- **A separate, parallel macOS job for `build.sh`.** Faster wall time, but two macOS runners per
  pull request, and hosted macOS runners are scarce.
- **Compile only the Swift files.** Fast, but does not check the bundle's layout or signing.

**Recommended:** run `build.sh` as it is, in the same macOS job.
**Chosen:** run `build.sh` as it is, in the same macOS job.
**Why:** the issue asks for `build.sh` itself, and it is what users run. The job only runs on
pull requests that change macOS code, so normal pull requests do not wait for it. One runner
keeps the pressure on scarce macOS capacity as it is.

### Decision 3: Does the macOS job run on pushes to `main`?

- **No. The nightly covers `main`.**
- **Yes, on every push.**

**Recommended:** no.
**Chosen:** no.
**Why:** the nightly was created so `main` does not pay for macOS on each push. It already runs
after each change to `main`, and it now also builds the bundle.

### Decision 4: How do the pull-request macOS job and the nightly share a cache?

- **The same `shared-key: macos`, saved only from `main`.** The nightly saves, and pull
  requests restore.
- **Separate keys.** The pull-request job never finds a cache, because it never runs on `main`.

**Recommended:** the same `shared-key`.
**Chosen:** the same `shared-key`.
**Why:** it keeps #16's rule (save only from `main`) and still gives pull requests a warm cache.

### Decision 5: Which checks must the installers' check mode pass?

- **Exit 0 on a runner that has what the installer needs.** The job installs the missing
  packages first, from the installer's own list.
- **Exit 0 or 1.** Only proves the script runs to the end.

**Recommended:** exit 0.
**Chosen:** exit 0.
**Why:** an exit of 1 also comes from a shell error under `set -eu`, so accepting it would hide the
faults the run is meant to find.

### Decision 6: What is linted?

- **Every tracked `*.sh` file with shellcheck, and `install.ps1` with PSScriptAnalyzer.**
- **Only `install.sh` and `install.ps1`.**

**Recommended:** every tracked `*.sh` file.
**Chosen:** every tracked `*.sh` file.
**Why:** the other four scripts are small, and `build.sh` and the integration installers are what
users run. Linting them costs nothing extra.

### Decision 7: How are PSScriptAnalyzer's style rules handled?

- **A settings file that excludes four named style rules, each with its reason.** Every other
  finding is fixed.
- **Rename every helper and replace `Write-Host`.** A large change to a working wizard.
- **Run only `Error` severity.** Hides the warnings that point at real faults.

**Recommended:** the settings file.
**Chosen:** the settings file.
**Why:** the wizard writes to the console on purpose, and its helper names are private to the
script. The other warning rules still run.

### Decision 8: How are the Nautilus helpers tested without Nautilus?

- **`unittest` with a fake `gi` module and a fake `koopagit-shell` script.** Standard library
  only.
- **pytest.** Needs a package install, and nothing else in the repository uses it.
- **Lint and byte-compile only.**

**Recommended:** `unittest` with fakes.
**Chosen:** `unittest` with fakes.
**Why:** the issue asks for a test of the helpers, and the fakes keep it free of GNOME packages.

### Decision 9: What happens to the three `#[cfg(unix)]` tests?

- **Windows counterparts for the two hook tests, and a fix to how hooks start on Windows. A
  comment on the settings test.**
- **Comments on all three.**

**Recommended:** counterparts for the hook tests, a comment on the settings test.
**Chosen:** counterparts for the hook tests, a comment on the settings test.
**Why:** hooks run on Windows through `cmd`, so a test is possible. Writing it shows that each
quoted argument reaches the hook with a stray backslash, and `raw_arg` with `cmd /S /C` fixes
that. A file's mode bits do not exist on Windows, so the settings test has nothing to check
there.
