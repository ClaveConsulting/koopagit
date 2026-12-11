# `koopagit update`: get the latest `main` itself, with no git steps for the user

Issue: #146

## Goal

`koopagit update` ends with the installation built from the latest `origin/main`, or with an
error the user does not fix with a git command. The user never runs `git switch`, `commit`,
`stash`, `reset`, `pull` or any other git command before or after it.

The update no longer builds in the checkout the installation was built from. It builds in a
folder that it owns and keeps between updates: the **update folder**. The checkout the
installation came from is only read. Its branch, index, working tree, stashes and git folder are
the same after `koopagit update` as before, in every state: another branch, a detached HEAD,
changes to tracked files, commits that are not on `origin/main`.

The cases that work today keep working: up to date (no install), behind (install the latest),
and an update whose install failed (the next run installs again).

All three platforms run the same code path. The build and install logic stays in `install.sh` /
`install.ps1`.

Out of scope: guarding against two `koopagit update` runs at the same time (today's command does
not guard either), prebuilt releases, and updating to anything other than `main`.

## What changes for the user

- The four refusals of today are gone: "not on a branch", "on branch '<b>', not main", "has local
  changes" and "has commits that are not on origin/main". In those states the update installs the
  latest `main` and leaves the checkout as it was.
- The first `koopagit update` after this change downloads the sources into the update folder and
  builds from nothing, which takes some minutes. Later updates reuse the folder's `target/` and
  build only what changed.
- When no source checkout is found, the update downloads the sources from
  `https://github.com/ClaveConsulting/koopagit.git` instead of failing.
- The output says which repository it follows, where it builds and what it installed.
- The update folder holds a full Rust build, several GB. The uninstallers remove it.

## Behaviour

### Step 1: the repository to follow

The update follows `main` of one repository URL, found like this (Decision 3):

1. The candidates are today's, in today's order: the build path (`CARGO_MANIFEST_DIR` of
   `koopagit-proc`, two up), then `KOOPAGIT_SRC` when it is set and not empty, then the
   installer's default checkout (`~/.local/src/koopagit` on macOS and Linux,
   `%LOCALAPPDATA%\KoopaGit\src` on Windows).
2. The first candidate that is a checkout (`Cargo.toml`, `crates/koopagit-proc/` and `.git`, as
   today) and that has a non-empty `remote.origin.url` gives the URL. It is read with
   `git config --get remote.origin.url`, run in that checkout. This is the only git command run
   in it.
3. When no candidate gives one, the URL is `https://github.com/ClaveConsulting/koopagit.git`, the
   same `REPO_URL` the installers clone.

Output, one line:

- `Source: <url> (origin of <checkout>)` when a checkout gave the URL.
- `Source: <url> (no source checkout found; using the KoopaGit repository)` otherwise.

After the first update, the installed binary is built in the update folder, so the build path is
the update folder. The update folder stores the URL as its own `remote.origin.url` (Step 3), so a
developer whose checkout follows a fork keeps following that fork.

### Step 2: check that this is an installation

As today, before any network access:

- The command refuses when the running binary (canonicalized) lies inside `<build path>/target/`:
  `error: this koopagit runs from a build folder (<exe>), not from an installation. Run <build path>/install.sh (Windows: install.ps1) to install it.`
- On macOS the binary must sit at `<folder>/KoopaGit.app/Contents/MacOS/koopagit-proc`, with
  today's message otherwise.

Today this check compares against the found source checkout. It now compares against the build
path, which is where `cargo build` put the running binary.

### Step 3: prepare the update folder

The update folder (Decision 2):

| Platform | Update folder |
|---|---|
| macOS | `~/Library/Caches/KoopaGit/update` |
| Linux | `${XDG_CACHE_HOME:-~/.cache}/koopagit/update` (an empty `XDG_CACHE_HOME` counts as unset) |
| Windows | `%LOCALAPPDATA%\KoopaGit\update` |

When `HOME` (macOS, Linux) or `LOCALAPPDATA` (Windows) is not set, the command fails with
`error: cannot find a folder to build in: <HOME or LOCALAPPDATA> is not set.`

It prints `Building in <update folder>` and then runs these steps, all inside the update folder
(Decision 4):

1. Create the folder and its parents when they are missing.
2. When `<folder>/.git` is not a directory, remove it when it is a file, and run `git init -q`.
   No git command runs in the folder before it has its own `.git` folder, so a git repository
   around it (for example a home folder kept in git) is never used.
3. Check that `git rev-parse --absolute-git-dir` names `<folder>/.git` (both canonicalized).
4. `git config remote.origin.url <url>`, with the URL from Step 1.
5. Print `Fetching main from <url>...`, then `git fetch --no-tags origin main`.
6. `git rev-parse FETCH_HEAD` gives the latest commit.

When step 3, 4, 5 or 6 fails, the folder's git data is damaged or half-made. The command prints
`The update folder's git data is damaged; downloading it again.`, removes `<folder>/.git` (and
nothing else), and runs steps 2 to 6 once more. When the second attempt fails, the command stops
with git's output: `error: git <args> failed:` followed by git's text. A fetch that fails because
there is no network therefore also ends here, after one retry.

Removing only `.git` keeps `target/`, so a recovered folder still builds incrementally.

### Step 4: decide

A record file, `<folder>/.git/koopagit-installed`, holds the full hash of the commit that the last
successful install built (Decision 5). The pending marker in the source checkout's git folder,
`koopagit-update-pending`, is no longer read or written. A marker left by an older update stays
where it is and does nothing.

A pure function decides, from three values: whether the build path equals the update folder
(both canonicalized; a build path that does not exist is not equal), the record's text (trimmed;
`None` when the file is missing), and the latest commit.

| State | Result | Output |
|---|---|---|
| Build path is the update folder, and the record equals the latest commit | Up to date | `KoopaGit is already up to date (<short hash> <subject>).`, status 0. Step 5 does not run. |
| Build path is the update folder, and the record holds another commit | Install | `Updating <record short>..<latest short>` |
| Anything else (the build path is another folder, or there is no record) | Install | `Installing <latest short> <subject>` |

`<short hash> <subject>` and the short hashes come from `git log -1 --format=%h %s` and
`git rev-parse --short`, run in the update folder. A record whose commit the folder does not have
shows its first 7 characters.

A binary installed by hand from a developer's checkout has that checkout as its build path, so
the next `koopagit update` installs `main` again even when the record matches.

### Step 5: check out and install

1. `git checkout --force --detach FETCH_HEAD`, then `git clean -ffdq`, in the update folder. The
   `clean` keeps ignored files, so `target/` stays. When either fails, the folder is recovered as
   in Step 3 (remove `.git`, steps 2 to 6, then this step) once. A second failure stops with git's
   output.
2. Remove the record file when it exists. A failure to remove it stops the update with
   `error: cannot remove <record>: <reason>`.
3. Run the installer with today's program, arguments and added environment, with the update
   folder as the source: `sh <folder>/install.sh --update` on macOS and Linux,
   `powershell.exe -NoProfile -ExecutionPolicy Bypass -File <folder>\install.ps1 -Update -Dest <dest>`
   on Windows. Its working folder is the update folder. Stdin, stdout and stderr are inherited, as
   today.
4. `KOOPAGIT_SRC` is removed from the installer's environment (Decision 6). The installers pull
   (`git pull --ff-only`) in the folder they build from when that folder equals `KOOPAGIT_SRC`
   or their default checkout. A pull on the update folder's detached HEAD would fail. With
   `KOOPAGIT_SRC` removed, the folder the installer builds from is never its default checkout.
5. When the installer exits with status 0: write the latest commit's full hash to the record
   file, and print:

   ```
   KoopaGit is updated to <short hash> <subject>.
   Built in <update folder>.
   ```

   A failure to write the record is printed as a warning,
   `warning: cannot write <record>: <reason>. The next koopagit update installs again.`, and the
   exit status stays 0.
6. Otherwise the record stays absent, and the command prints today's
   `error: the update failed. The installer's log is at <log path>. Run koopagit update again to retry.`
   with exit status 1. The next run finds no record and installs again.

The installer builds `<folder>/target/` (`cargo build --manifest-path` on macOS and Windows,
`cargo install --path` on Linux, which uses the workspace's `target/` for a local path). Each
update after the first reuses it.

### The messages that are gone

These strings are removed from `update.rs`, and no message of the command asks for a git command:

- `... is not on a branch. Switch it to main, then run koopagit update again.`
- `... is on branch '<b>', not main. Switch it to main, then run koopagit update again.`
- `... has local changes. Commit or discard them, then run koopagit update again.`
- `... has commits that are not on origin/main, so it cannot fast-forward. Run its installer yourself, or reset it to origin/main.`
- The "cannot find the KoopaGit source checkout" error, since a missing checkout now falls back to
  the KoopaGit repository URL.

The errors that remain: a build-folder binary or a macOS binary outside `KoopaGit.app` (Step 2), no
`HOME` / `LOCALAPPDATA` (Step 3), a git step that fails twice, for example with no network
(Step 3), and a failed installer (Step 5).

### Uninstall

Both uninstallers remove the update folder when it exists (Decision 7), after KoopaGit's files,
whatever the answer about settings:

- `install.sh --uninstall`: `rm -rf` of `$HOME/Library/Caches/KoopaGit/update` on macOS and of
  `${XDG_CACHE_HOME:-$HOME/.cache}/koopagit/update` on Linux, then `ok "Removed <folder>"`.
- `install.ps1 -Uninstall`: `Remove-Item -Recurse -Force` of `$env:LOCALAPPDATA\KoopaGit\update`
  in the non-elevated process, then `Ok "Removed <folder>"`. When the removal fails, it prints a
  `Warn` with the folder and goes on.

The rest of both installers is unchanged. In particular `--update` / `-Update` and the default
checkout's `git pull` stay as they are.

### Documentation

- `README.md`, the `**Update:**` paragraph becomes: "**Update:** run `koopagit update`. It
  downloads the latest `main` into a folder of its own and runs that folder's installer with
  `--update`. Your install location, `koopagit` command and file-manager integration stay as they
  are. The checkout you installed from is not changed, whatever branch or changes it has. The
  folder is `~/Library/Caches/KoopaGit/update` on macOS, `~/.cache/koopagit/update` on Linux and
  `%LOCALAPPDATA%\KoopaGit\update` on Windows. It keeps the build, so later updates are faster.
  Uninstalling removes it. Running the install command again also works."
- `docs/divergences.md`, the `update (command line)` row's koopagit column becomes:
  "`koopagit update` fetches `main` from the origin of the checkout the installation was built
  from (or from the KoopaGit repository) into a folder of its own, and runs that folder's
  installer with `--update`. The checkout is not changed. Not reachable as `/command:update`."
  The other columns stay.
- The doc comment at the top of `update.rs` says the same in one or two sentences.

## Code layout

All in `crates/koopagit-proc/src/update.rs`, plus the two installers' uninstall paths and the
docs. No new dependency.

- `Env` gains `xdg_cache_home: Option<OsString>`, read from `XDG_CACHE_HOME`.
- New pure functions, tested on every platform through the `Os` value:
  - the update folder, from an `Os` value and `Env` (Step 3's table);
  - the source URL, from the candidates and a function that reads a candidate's origin URL
    (Step 1), returning the URL and the checkout that gave it;
  - the decision, from "built here", the record and the latest commit (Step 4).
- `installer_command` takes the update folder as its source. The build-folder check moves into
  its own function that takes the build path and the running binary.
- `Checkout`, `Commits`, `refusal`, `read_checkout`, `read_commits`, `pending_marker`, `PENDING`,
  `not_found` and the old `Decision` variants `Refuse`, `Reinstall` and `FastForward` are removed.
- `run()` and `update(os, env, build_dir, exe)` keep their signatures.

## Tests

In `update.rs`. The tests that assert the removed messages (`decision_table`,
`git_state_and_decision`, `update_runs_the_installer_and_retries_a_failed_one`,
`not_found_lists_every_candidate`) are replaced by these:

- **Pure functions.**
  - The update folder for each `Os`, including an empty and a set `XDG_CACHE_HOME`, and the
    error when `HOME` or `LOCALAPPDATA` is missing.
  - The source URL: the first candidate that is a checkout with an origin wins; a checkout without
    an origin is skipped; with none, the KoopaGit repository URL.
  - Every row of Step 4's table, including a build path that is not the update folder with a
    matching record.
  - The build-folder check, and the installer command for each `Os` with the update folder as its
    source (the existing installer tests, adjusted).
- **Update folder, against a bare `origin` in a temporary folder.** No installer runs:
  - A missing folder is created and checked out at `origin/main`.
  - A folder that is behind is moved to the latest commit; an untracked file is removed; an ignored
    `target/keep` file stays.
  - A damaged folder recovers, and `target/keep` stays: a `.git` that is a file, a `.git` folder
    with a garbage `HEAD`, and a leftover `.git/index.lock`.
  - A folder whose parent is itself a git repository gets its own `.git`, and the parent
    repository is not changed.
- **The whole command, on Unix, with a stand-in `install.sh`** that appends its arguments, its
  working folder and `${KOOPAGIT_SRC-unset}` to a file at an absolute path, and exits with a code
  read from a file. `Env.home` and `Env.xdg_cache_home` point into the temporary folder, and
  `KOOPAGIT_SRC` is set in the test's `Env` only:
  1. The user's checkout (a clone of the bare `origin`) is on branch `feature`, has one commit not
     on `origin/main`, a change to a tracked file, a staged change and one stash entry. Run with
     the checkout as the build path. The installer runs once, in the update folder, with
     `--update`, and sees `KOOPAGIT_SRC` unset. The update folder is at `origin/main`. The
     checkout's branch, `HEAD`, `git status --porcelain`, `git stash list` and the list of files
     in its git folder are byte-for-byte the same as before.
  2. The same with the checkout on a detached HEAD.
  3. Run with the update folder as the build path: up to date, no install.
  4. Push a new commit to `origin`, and make the installer exit with 1: the update fails with the
     log message, and there is no record. Run again with exit 0: the installer runs again, and
     the record holds the new commit. Run again: up to date.
  5. Run with a build path that does not exist and `KOOPAGIT_SRC` naming the checkout: the URL
     comes from that checkout.
- The installers' uninstall changes have no automated tests. `sh -n install.sh` must pass.

## To-dos

None.

## Decisions

### Decision 1: Does the update change the checkout the installation was built from?

- **No. It builds in a folder it owns and only reads the checkout.** The checkout keeps its
  branch, changes, commits and stashes.
- **Save the checkout's state (stash, switch to `main`) and restore it afterwards.**
- **Fast-forward the checkout in place, as today.** It needs the four refusals the issue removes.

**Recommended:** build in a folder it owns.
**Chosen:** build in a folder it owns.
**Why:** the owner decided this in the issue. Saving and restoring would leave the user's work in
a stash on `main` when an update is interrupted, and would change files under them while it builds.

### Decision 2: Where is the update folder?

- **The platform's cache folder:** `~/Library/Caches/KoopaGit/update`,
  `${XDG_CACHE_HOME:-~/.cache}/koopagit/update`, `%LOCALAPPDATA%\KoopaGit\update`.
- **The installer's default checkout** (`~/.local/src/koopagit`, `%LOCALAPPDATA%\KoopaGit\src`),
  when it is not the user's working checkout.
- **A data or state folder** (`~/.local/state/koopagit/update`,
  `~/Library/Application Support/KoopaGit/update`).

**Recommended:** the platform's cache folder.
**Chosen:** the platform's cache folder.
**Why:** everything in the folder can be made again from the network, which is what cache
folders are for. A cleaner that empties the cache costs one full build, and the update recovers by
itself. The installer's default checkout may be one the user edits, and the command cannot tell
it from a checkout the installer made, so using it would break Decision 1.

### Decision 3: Which repository does the update follow?

- **The origin URL of the first source checkout found, else the KoopaGit repository.** The
  candidates and their order are today's.
- **Always the KoopaGit repository URL.**
- **Fail when no source checkout is found, as today.**

**Recommended:** the origin of the first checkout found, else the KoopaGit repository.
**Chosen:** the origin of the first checkout found, else the KoopaGit repository.
**Why:** today's update follows the checkout's `origin`, so a fork keeps working. The update
folder stores the URL as its own origin, so the fork is still followed once the build path is the
update folder. When no checkout exists, the installer would clone the KoopaGit repository too, so
the update does the same instead of failing with an error the user cannot act on.

### Decision 4: How is the update folder made and kept?

- **Its own repository: `git init`, origin set to the URL, `git fetch origin main`, then a
  forced detached checkout and `git clean`.** A failed git step removes only `.git` and tries
  once more.
- **A detached `git worktree` of the user's checkout.**
- **A fresh `git clone` into a new folder each time, swapped in when it is done.**

**Recommended:** its own repository, recovered by removing `.git`.
**Chosen:** its own repository, recovered by removing `.git`.
**Why:** a worktree adds an entry to the user's checkout and shows in its worktree list, and it
breaks when the user moves or deletes that checkout. A fresh clone each time loses `target/` and
rebuilds everything. `git init` on a folder that lacks `.git` also handles a missing folder and a
half-made one the same way. Removing only `.git` on a failure keeps the build. At worst it costs
one download of the repository, which is about 7 MB today.

### Decision 5: How does the update know what is installed?

- **A record of the last installed commit in the update folder's git folder, plus a check that the
  running binary was built in the update folder.**
- **The update folder's `HEAD` with a pending marker, like today's checkout `HEAD`.**
- **A commit hash compiled into the binary by a build script.**

**Recommended:** a record file plus the build-path check.
**Chosen:** a record file plus the build-path check.
**Why:** the folder's `HEAD` moves at checkout, before the install succeeds, so it needs a second
marker anyway. One record written only after a successful install covers both "up to date" and
"the last update failed". The build-path check catches an installation made by hand from another
checkout, which the record alone would call up to date. A build script was rejected in #67
because it must run again on every commit.

### Decision 6: How does the installer avoid pulling in the update folder?

- **Remove `KOOPAGIT_SRC` from the installer's environment.**
- **Change both installers so `--update` / `-Update` never pulls.**

**Recommended:** remove `KOOPAGIT_SRC` from the installer's environment.
**Chosen:** remove `KOOPAGIT_SRC` from the installer's environment.
**Why:** the installers pull only in `KOOPAGIT_SRC` or their default checkout, and the update
folder is neither once `KOOPAGIT_SRC` is gone. It needs no installer change, and a person who runs
`install.sh --update` by hand in the default checkout still gets the pull.

### Decision 7: Do the uninstallers remove the update folder?

- **Yes, both uninstallers remove it.**
- **No; the README says where it is and that it can be deleted.**

**Recommended:** yes, both remove it.
**Chosen:** yes, both remove it.
**Why:** the folder holds a full release build of several GB that only `koopagit update` uses.
Leaving it after an uninstall would leave that space used with nothing to tell the user.
