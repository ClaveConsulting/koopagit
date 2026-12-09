# Plan: `koopagit update`

**Goal**: `koopagit update` fast-forwards the source checkout an installation was built from to
`origin/main` and runs that checkout's installer in a new `--update` / `-Update` mode.

**Spec**: docs/superpowers/specs/2026-12-09-koopagit-update-update-the-installed-koo-design.md

## Drift

- The spec says `main.rs` handles `update` "right after `cli::parse`". Today `main.rs` calls
  `koopagit_dialogs::platform::init()` (which on macOS selects a windowing backend with a regular
  Dock activation policy) and starts the temp-file purge thread before parsing. The build parses
  the subcommand syntax first, returns for `update` before `platform::init` and the purge thread,
  and only then sets up windowing for every other command. The upstream `/command:` syntax is
  parsed where it is today, so `/command:update` still opens About.
- `cli.rs`'s `table_matches_the_launcher` test requires every `SPECS` entry to be a launcher
  command in `COMMANDS`. `update` is deliberately not in `COMMANDS` (Decision 1), so the test
  gains one named exception.
- The Step 2 refusal text reads "Run <src>/install.sh (Windows: install.ps1)". The build prints the
  one installer path for the platform it runs on: `<src>/install.sh`, or `<src>\install.ps1` on
  Windows.
- Step 5 finds the macOS command folder by a `koopagit` file "whose text contains the running
  binary's path". A plain substring test lets a `/Users/u/Applications/KoopaGit.app/...` wrapper
  match `/Applications/KoopaGit.app/...`, which the spec's Tests section forbids. The build
  matches the path only as a whole word, between quotes, spaces or line ends.
- `koopagit-proc` has no dev-dependencies today. It gets `tempfile` (already a workspace
  dependency) as a dev-dependency for the git-state test. No new crate enters the lock file.

## Global constraints

- Command line: `spec("update", "Update KoopaGit to the latest version of its source", None, &[])`.
  No options, no paths. Not reachable as `/command:update`.
- Progress to stdout; errors to stderr as `error: <message>`; status 0 on success or up to date,
  1 on failure or refusal. Never opens a window.
- `GitExePath` is applied to `KOOPAGIT_GIT` before the update, through one shared function.
- Every git call goes through `koopagit_core::git_cli::Git`.
- Candidates, in order: build path (`CARGO_MANIFEST_DIR` two levels up), non-empty `KOOPAGIT_SRC`,
  `~/.local/src/koopagit` (macOS, Linux) or `%LOCALAPPDATA%\KoopaGit\src` (Windows). A checkout
  has `Cargo.toml`, `crates/koopagit-proc/` and `.git`.
- Pending marker: `<git dir>/koopagit-update-pending`.
- Every message text in Steps 1 to 5 of the spec, verbatim.
- Log paths: `~/Library/Logs/KoopaGit/install.log`; `${XDG_STATE_HOME:-~/.local/state}/koopagit/install.log`
  (empty counts as unset); `%LOCALAPPDATA%\KoopaGit\install.log`.
- `cfg(target_os)` only in `Os::current()`.
- Installer `--update`: no questions, no `PATH` changes, keep the existing setup;
  `error: KoopaGit is not installed; run the installer without --update` (`-Update` on Windows).
- `updatecheck` text from the spec's `updatecheck` section; title stays "Check for Updates".

## File list

- `crates/koopagit-proc/src/update.rs` (new): the whole command, its pure functions and their tests.
- `crates/koopagit-proc/src/main.rs`: early return for `update`; shared `GitExePath` function.
- `crates/koopagit-proc/src/cli.rs`: the `update` entry in `SPECS` and its parse tests.
- `crates/koopagit-proc/Cargo.toml`: `tempfile` dev-dependency.
- `install.sh`: the `--update` option.
- `install.ps1`: the `-Update` switch.
- `crates/koopagit-dialogs/src/extras.rs`: the new `updatecheck` message.
- `README.md`: the `**Update:**` line and the options table row.
- `docs/divergences.md`: the `updatecheck` row and the new `update` row.

## Tasks

### Task 1: the installers' update mode
Both installers accept `--update` / `-Update`: they update an existing installation with its
current settings and ask nothing, and they refuse when nothing is installed.
Spec: "Installer: `--update` / `-Update`", Decision 5, and the README options row under
"Documentation". Files: `install.sh`, `install.ps1`, `README.md` (the options table row only).
Produces for task 2: `sh <src>/install.sh --update` reading `KOOPAGIT_APPS_DIR` and
`KOOPAGIT_BIN_DIR`, and `install.ps1 -Update -Dest <folder>`. The test is `sh -n install.sh`
plus running `install.sh --update` without an installation in a temporary `HOME`, which must
stop with the not-installed error. The real macOS update run is checked at the end of task 2.

### Task 2: the `koopagit update` command
`koopagit update` finds the checkout, refuses the unsafe cases, fetches, decides, fast-forwards,
runs the installer and reports the result or the log path.
Spec: Goal, "Command line", Steps 1 to 5, "Code layout", "Tests", Decisions 1 to 4.
Files: `update.rs`, `main.rs`, `cli.rs`, `crates/koopagit-proc/Cargo.toml`.
Interfaces inside `update.rs`: `Os` (`Macos`, `Linux`, `Windows`, `Os::current()`); `Env`
(home, `LOCALAPPDATA`, `KOOPAGIT_SRC`, `XDG_STATE_HOME`, `PATH` entries, read once by
`Env::current()`); `source_candidates(os, build_dir, &Env) -> Vec<PathBuf>`;
`is_checkout(&Path) -> bool`; `installer_command(os, src, exe, bin_dir) -> Result<Installer, String>`
where `Installer` holds program, arguments and added environment; `command_folder(dirs, exe, read)
-> Option<PathBuf>`; `log_path(os, &Env) -> Option<PathBuf>`; `State` and
`decide(src, &State) -> Decision` with `Decision` one of `Refuse(String)`, `UpToDate`,
`Reinstall`, `FastForward`; `run() -> ExitCode`. In `main.rs`: `apply_git_exe_path(&Settings)`.
Tests: every pure function per the spec's Tests section, the CLI parse tests, and the git-state
test against a bare `origin` and a clone in a temporary folder.

### Task 3: `updatecheck` points to `koopagit update`, and the docs
`updatecheck` shows the new message, and the README and `docs/divergences.md` describe the
command. Spec: "`updatecheck`", "Documentation", "What TortoiseGit does".
Files: `extras.rs`, `README.md`, `docs/divergences.md`.

## Spec coverage

- Goal, Command line, Steps 1 to 5, Code layout, Tests, Decisions 1 to 4: task 2.
- Installer `--update` / `-Update`, Decision 5: task 1.
- `updatecheck`, Documentation, What TortoiseGit does: task 3 (the options table row: task 1).
- To-dos: none.
