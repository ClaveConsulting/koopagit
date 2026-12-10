# `koopagit update`: update the installed KoopaGit from the command line

Issue: #67

## Goal

`koopagit update`, typed in a terminal with no other arguments, updates the installed KoopaGit to
the latest `main` on macOS, Linux and Windows:

1. It finds the source checkout the installation was built from.
2. It fetches `main` from that checkout's `origin`. When the checkout is already at that commit, it
   prints that KoopaGit is up to date and exits with status 0.
3. Otherwise it fast-forwards the checkout and runs that checkout's own installer without asking
   questions. The installer keeps the install location, the `koopagit` command's folder and the
   file-manager integration the user chose at install time. On macOS Finder still restarts.
4. When the build or install fails, it prints the path of the installer's log and exits with
   status 1. Running `koopagit update` again retries the install, even though the checkout is
   already at the latest commit.
5. It refuses, with a message that says what to do, when the checkout has local changes, is not
   on `main`, cannot fast-forward, cannot be found, or when the running `koopagit` is a build
   folder's binary rather than an installation.

The build and install logic stays in `install.sh` / `install.ps1`. KoopaGit does not reimplement it
in Rust.

Out of scope: an update server, prebuilt releases, update notifications, a GUI for updating, and
updating to anything other than `origin`'s `main`.

## What TortoiseGit does

TortoiseGit has no `update` command. Its update path is `/command:updatecheck`: it downloads a
version file and offers an installer download. KoopaGit keeps `updatecheck` (it has no update
server) and changes its message to point to `koopagit update`. `koopagit update` is an addition
beyond TortoiseGit that the user asked for, and is recorded in `docs/divergences.md`.

## Behaviour

### Command line

- `koopagit update` is a new entry in `SPECS` (`crates/koopagit-proc/src/cli.rs`):
  `spec("update", "Update KoopaGit to the latest version of its source", None, &[])`. It takes no
  options and no paths, and shows in `koopagit --help`.
- `main.rs` handles it right after `cli::parse`, before repository discovery, and returns its exit
  code. It never opens a window. Progress goes to stdout, and errors go to stderr as
  `error: <message>`.
- The TortoiseGitProc syntax `/command:update` is **not** added (Decision 1). It stays an unknown
  command, which opens About, like TortoiseGitProc does for any unknown command.
- Before the update runs, the launcher applies the `GitExePath` setting to `KOOPAGIT_GIT`, as it
  does for every other command. The block in `main.rs` that does this moves into a small function
  that both paths call. All git calls go through `koopagit_core::git_cli::Git`, which honours
  `KOOPAGIT_GIT`.

### Step 1: find the source checkout

The candidates, in this order (Decision 2):

1. The folder the running binary was built from: `env!("CARGO_MANIFEST_DIR")` of `koopagit-proc`,
   two levels up. Every install path builds in place from a checkout (`cargo build` on macOS and
   Windows, `cargo install --path` on Linux), so this is where the installation came from.
2. `KOOPAGIT_SRC`, when it is set and not empty.
3. The installer's default: `~/.local/src/koopagit` on macOS and Linux,
   `%LOCALAPPDATA%\KoopaGit\src` on Windows.

The first candidate that is a checkout wins. A checkout has `Cargo.toml`, `crates/koopagit-proc/`
and `.git` (a folder or a file). When none is a checkout, the command fails with:

```
error: cannot find the KoopaGit source checkout this installation was built from.
Looked in:
  <candidate 1>
  <candidate 2>
  <candidate 3>
Run the installer again instead; see https://github.com/ClaveConsulting/koopagit#install
```

It prints `Source: <path>` once it has one.

### Step 2: check that this is an installation

`std::env::current_exe()`, canonicalized, is the running binary. The command refuses when that
binary lies inside the checkout's `target/` folder:
`error: this koopagit runs from a build folder (<path>), not from an installation. Run <src>/install.sh (Windows: install.ps1) to install it.`

The installer command is built from the binary's path and the platform (see Step 5). On macOS the
binary must sit at `<folder>/KoopaGit.app/Contents/MacOS/koopagit-proc`. Otherwise the command
refuses with `error: koopagit update only updates KoopaGit.app; this koopagit runs from <path>.`

### Step 3: read the checkout's state

With `Git::new(<src>)`:

| What | Git command |
|---|---|
| Current branch | `git symbolic-ref --quiet --short HEAD` (fails on a detached HEAD) |
| Local changes | `git status --porcelain --untracked-files=no` (non-empty means changes) |
| Fetch | `git fetch origin main` (prints `Fetching origin main...` first) |
| Local commit | `git rev-parse HEAD` |
| Latest commit | `git rev-parse FETCH_HEAD` |
| Can fast-forward | `git merge-base --is-ancestor HEAD FETCH_HEAD` (status 0 means yes) |
| Earlier update failed | `<git dir>/koopagit-update-pending` exists; the git dir comes from `git rev-parse --absolute-git-dir` |

The branch and local-change checks run before the fetch, so a refused update needs no network.
Untracked files do not count as local changes: they do not block a fast-forward. When a fast-forward
would overwrite one, `git merge --ff-only` fails and its message is shown.

A failed `git fetch` stops the update: `error: git fetch origin main failed:` followed by git's
output.

### Step 4: decide

A pure function turns the state into one of these results (Decision 3):

| State | Result | Output |
|---|---|---|
| Detached HEAD | Refuse | `error: the source checkout <src> is not on a branch. Switch it to main, then run koopagit update again.` |
| Branch is not `main` | Refuse | `error: the source checkout <src> is on branch '<b>', not main. Switch it to main, then run koopagit update again.` |
| Local changes | Refuse | `error: the source checkout <src> has local changes. Commit or discard them, then run koopagit update again.` |
| Local commit equals the latest, no pending marker | Up to date | `KoopaGit is already up to date (<short hash> <subject>).`, status 0 |
| Local commit equals the latest, pending marker | Install, no fast-forward | `The last update did not finish. Installing <short hash> again.` |
| Local commit is an ancestor of the latest | Fast-forward, then install | `Updating <old short>..<new short>` |
| Otherwise | Refuse | `error: the source checkout <src> has commits that are not on origin/main, so it cannot fast-forward. Run its installer yourself, or reset it to origin/main.` |

The checks are in that order: branch, then local changes, then commits.

### Step 5: fast-forward and install

1. When the result says so, run `git merge --ff-only FETCH_HEAD`. A failure stops the update with
   git's output.
2. Create the pending marker (an empty file).
3. Run the installer as a child process with inherited stdin, stdout and stderr, and wait for it.
   The installer draws its usual screens in the same terminal.

   | Platform | Program and arguments | Environment added |
   |---|---|---|
   | macOS | `sh <src>/install.sh --update` | `KOOPAGIT_APPS_DIR=<folder holding KoopaGit.app>`; `KOOPAGIT_BIN_DIR=<folder of the koopagit command>` when found (below) |
   | Linux | `sh <src>/install.sh --update` | none |
   | Windows | `powershell.exe -NoProfile -ExecutionPolicy Bypass -File <src>\install.ps1 -Update -Dest <folder of koopagit-proc.exe>` | none |

   On macOS the `koopagit` command is a wrapper script that `exec`s
   `<app>/Contents/MacOS/koopagit-proc`. The command's folder is the first folder, from the
   entries of `PATH` followed by `~/.local/bin`, that holds a file named `koopagit` whose text
   contains the running binary's path. When none matches, `KOOPAGIT_BIN_DIR` is left as the user's
   environment has it, and the installer uses its default.

   Windows runs the installer in the same way and waits (Decision 4). The installer's
   `Copy-Replacing` already renames a file it cannot delete, and Windows allows renaming a running
   `.exe`, so the running `koopagit-proc.exe` does not block the copy. The `.old-*` file is removed
   by the next install.
4. When the installer exits with status 0: remove the pending marker, and print
   `KoopaGit is updated to <short hash> <subject>.`
5. Otherwise, keep the marker, and print to stderr:
   `error: the update failed. The installer's log is at <log path>. Run koopagit update again to retry.`
   The exit status is 1.

The log path is a pure function of the platform and the environment, matching the installers:

| Platform | Log path |
|---|---|
| macOS | `~/Library/Logs/KoopaGit/install.log` |
| Linux | `${XDG_STATE_HOME:-~/.local/state}/koopagit/install.log` (an empty `XDG_STATE_HOME` counts as unset) |
| Windows | `%LOCALAPPDATA%\KoopaGit\install.log` |

### Installer: `--update` / `-Update`

A new option on both installers (Decision 5): "update the existing installation, keeping its
settings, without asking." A person may also run it by hand.

`install.sh --update`:

- Sets `assume_yes=1`, so nothing is asked and no terminal is needed. It works with `--yes` and
  conflicts with nothing else. `--check` and `--uninstall` still win when given with it.
- After the checks, when no installation is found, it stops with
  `error: KoopaGit is not installed; run the installer without --update`. An installation is
  `KoopaGit.app` in `$KOOPAGIT_APPS_DIR` (when set), `/Applications` or `~/Applications` on macOS,
  and `$cargo_bin/koopagit-proc` on Linux.
- `recommend` keeps the existing setup instead of the recommended one:
  - No `PATH` changes on either platform (`fix_path` stays empty).
  - macOS: `apps_dir` and `bin_dir` are chosen as today. `KOOPAGIT_APPS_DIR` wins, then the
    detected `KoopaGit.app`. `KOOPAGIT_BIN_DIR` wins, then `~/.local/bin`.
  - Linux: `link_cmd=0`, because the existing `koopagit` link points into the cargo bin folder and
    keeps working after the binaries are replaced. `with_nautilus=1` only when
    `${XDG_DATA_HOME:-~/.local/share}/nautilus-python/extensions/koopagit_nautilus.py` exists.
    `env_d=1` only when `${XDG_CONFIG_HOME:-~/.config}/environment.d/koopagit.conf` exists.
    `restart_nautilus` follows today's rule when `with_nautilus=1`.
- The rest of the flow is unchanged: the screens, missing prerequisites, `update_source`, the
  build, the install and the verification.
- The header comment and `--help` list `--update`.

`install.ps1 -Update`:

- A new `[switch]$Update` parameter. It acts as `-Yes` everywhere `$Yes` is read.
- `Dest` is `-Dest` when given, else `Get-InstalledDest`. When that folder has no
  `koopagit-proc.exe`, it fails with
  `KoopaGit is not installed; run the installer without -Update`.
- `Register` is `[bool]$Explorer -or (Test-ExplorerRegistered)`, as today.
- `AddPath` is `$false`.
- The comment-based help lists `-Update`.

### `updatecheck`

`koopagit_dialogs::extras::updatecheck` shows:

```
KoopaGit <version>

KoopaGit has no update server, so it cannot check for updates.
To update, run this in a terminal:

    koopagit update
```

The title stays "Check for Updates". The product name in the message is now "KoopaGit", as
CLAUDE.md requires.

### Documentation

- `README.md`, Install section: the `**Update:**` line becomes
  "**Update:** run `koopagit update`. It fetches the latest `main` into the source checkout your
  installation was built from, and runs that checkout's installer with `--update`. Your install
  location, `koopagit` command and file-manager integration stay as they are. Running the install
  command again also works." The options table gains the row
  `` `--update` / `-Update` | Update the existing installation with its current settings, without asking ``.
- The manual-install sections' update lines stay as they are.
- `docs/divergences.md`, "Remaining commands" table:
  - The `updatecheck` row's koopagit column becomes "Shows the version and tells the user to run
    `koopagit update`." The reason stays "No koopagit update server."
  - A new row, `update` (command line): TortoiseGit has no such command (it updates through
    `updatecheck` and a downloaded installer). koopagit: "`koopagit update` fast-forwards the source
    checkout the installation was built from to `origin/main` and runs its installer with
    `--update`. Not reachable as `/command:update`." Reason: "Addition requested by the user (#67).
    There are no prebuilt releases, so an update is a rebuild from source."

## Code layout

- `crates/koopagit-proc/src/update.rs`, a new module, holds the whole command:
  - Pure, unit-tested functions: the source candidates (given the build path, `KOOPAGIT_SRC` and
    the home or `LOCALAPPDATA` folder), the decision (given the state record from Step 3), the
    installer command (given an `Os` value, the checkout, the binary's path and the command
    folder), the macOS command folder (given the folders to search and a function that reads a
    file), and the log path (given an `Os` value and the environment values it reads).
  - `Os` is an enum with `Macos`, `Linux` and `Windows`. `Os::current()` is the only place with
    `cfg(target_os = ...)`, so every platform's branch is tested on every platform.
  - `run() -> ExitCode` collects the state with git, calls the pure functions, and runs the
    processes.
- `cli.rs` gets the `SPECS` entry, and `main.rs` gets the early return and the shared `GitExePath`
  function.
- No new dependencies. `tempfile` is already a workspace dependency, for the tests.

## Tests

- `cli.rs`: `parse(["update"])` gives an `Invocation` with command `update`, and
  `parse(["update", "x"])` is a usage error.
- `update.rs`, pure functions:
  - The source candidates keep their order, skip an empty `KOOPAGIT_SRC`, and use the Windows
    default for `Os::Windows`.
  - Every row of the decision table in Step 4, including the pending marker on an equal commit.
  - The installer command for each `Os`: program, arguments, added environment. macOS without a
    command folder adds no `KOOPAGIT_BIN_DIR`. A binary under `<src>/target/` is refused. A macOS
    binary outside a `KoopaGit.app` is refused.
  - The macOS command folder: the first matching folder wins, and a `koopagit` file that names
    another binary does not match.
  - The log path for each `Os`, including an empty `XDG_STATE_HOME`.
- `update.rs`, git state: a test creates a bare `origin` and a clone in a temporary folder, and
  checks the state and the decision for: up to date, behind (it can fast-forward), ahead, diverged,
  local changes, and another branch. It runs no installer and no build.
- The installers have no automated tests. Before the build is done, `sh -n install.sh` must pass.
  On a macOS machine, run `install.sh --update` from the checkout and check that it keeps the
  install location without asking.

## To-dos

None.

## Decisions

### Decision 1: Is `update` also reachable as `/command:update`?

- **Only `koopagit update`.** The TortoiseGitProc syntax keeps upstream's command set, and an
  unknown command opens About, as upstream does.
- **Both syntaxes.** Every `koopagit <command>` also has a `/command:` form today.

**Recommended:** only `koopagit update`.
**Chosen:** only `koopagit update`.
**Why:** the `/command:` syntax exists for the shell extensions, and no menu calls `update`. The
update needs a terminal to show the installer's screens. A `/command:update` from a file manager
would run with no terminal to show them.

### Decision 2: How does the command find the source checkout?

- **The build path first, then `KOOPAGIT_SRC`, then the installer's default.** The build path is
  compiled into the binary with `CARGO_MANIFEST_DIR`.
- **A file the installer writes at install time, naming the checkout.** It needs an installer
  change on both platforms, and older installations have no such file.
- **Only `KOOPAGIT_SRC` and the default, as the installer does.**

**Recommended:** the build path first, then `KOOPAGIT_SRC`, then the default.
**Chosen:** the build path first, then `KOOPAGIT_SRC`, then the default.
**Why:** every install path builds in place from a checkout, so the build path names the exact
checkout, including a developer's clone. It works for installations that exist today. The
fallbacks cover a binary copied from another machine.

### Decision 3: When is KoopaGit "already up to date"?

- **The checkout's `HEAD` equals the fetched `origin/main`, and no earlier update failed.** A
  marker file in the git folder records an update that has not finished.
- **Only the checkout's `HEAD` equals the fetched `origin/main`.** A failed build would then be
  "up to date" on the next run.
- **The commit the binary was built from equals `origin/main`.** It needs a build script that
  reads git, and that build script must rerun on every commit.

**Recommended:** `HEAD` equals `origin/main`, and no earlier update failed.
**Chosen:** `HEAD` equals `origin/main`, and no earlier update failed.
**Why:** the issue asks for a retry after a failed build, and the marker gives one without a build
script. A person who runs `git pull` in the checkout by hand without reinstalling is the only case
it misses. That person can run the installer.

### Decision 4: How does Windows replace the running `koopagit-proc.exe`?

- **Run the installer and wait, in the same console.** The installer renames files it cannot
  delete, and Windows allows renaming a running program.
- **Start the installer as a detached process and exit at once.** The result and the log path
  would then not come back to the `koopagit update` that started it.

**Recommended:** run the installer and wait.
**Chosen:** run the installer and wait.
**Why:** `install.ps1`'s `Copy-Replacing` already renames a locked file out of the way. The same
mechanism handles the Explorer extension's DLL today. Waiting keeps the same flow on all three
platforms, including the exit status and the log path on failure.

### Decision 5: How does the installer keep the user's earlier choices?

- **A new `--update` / `-Update` mode in the installers.** It takes no questions, makes no `PATH`
  changes, and keeps the file-manager integration only where it is installed. `koopagit update`
  also passes the locations only it can see (the macOS app folder and the command folder).
- **`--yes` with environment variables.** `--yes` uses the recommended setup. That setup adds
  folders to `PATH`, links the `koopagit` command, and installs the Nautilus extension even when the
  user turned these down at install time.

**Recommended:** a new `--update` / `-Update` mode.
**Chosen:** a new `--update` / `-Update` mode.
**Why:** only the installer knows its own files, and `--yes` would undo choices the user made. The
mode is also useful from a clone by hand. The locations it cannot detect (a custom macOS folder)
come from `koopagit update`, through the environment variables the installer already reads.
