# Plan: `koopagit update` builds in a folder of its own

## Goal

`koopagit update` fetches the latest `origin/main` into its own update folder, installs from there, and never changes the checkout the installation came from.

## Spec

`docs/superpowers/specs/2026-12-11-koopagit-update-get-the-latest-main-itse-design.md`. This plan cites its steps and decisions and does not restate them.

## Drift

None found. The tree matches the spec's account of `update.rs`, `install.sh` and `install.ps1`. `install.sh` already takes `src` from its own folder first, so running it from the update folder needs no installer change (Decision 6).

## Global constraints

- Update folder: macOS `~/Library/Caches/KoopaGit/update`; Linux `${XDG_CACHE_HOME:-~/.cache}/koopagit/update` (empty `XDG_CACHE_HOME` is unset); Windows `%LOCALAPPDATA%\KoopaGit\update`.
- Missing `HOME` / `LOCALAPPDATA`: `error: cannot find a folder to build in: <HOME or LOCALAPPDATA> is not set.`
- Default repository URL: `https://github.com/ClaveConsulting/koopagit.git`.
- Record file: `<folder>/.git/koopagit-installed`, the full hash of the last successfully installed commit. The old `koopagit-update-pending` marker is never read or written.
- The only git command run in the user's checkout is `git config --get remote.origin.url`.
- Recovery removes only `<folder>/.git`, never `target/`. One retry, then stop with `error: git <args> failed:` and git's text.
- The installer runs with `KOOPAGIT_SRC` removed from its environment, with the update folder as working folder and as source.
- No message of the command asks the user for a git command. Output strings are exactly those in spec Steps 1, 3, 4, 5.
- Product name in text stays as the spec writes it. No new dependency.
- Verification: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`.

## File list

- `crates/koopagit-proc/src/update.rs`: the whole command (Steps 1 to 5), its pure functions and its tests.
- `install.sh`: the uninstall removes the update folder.
- `install.ps1`: the uninstall removes the update folder.
- `README.md`: the `**Update:**` paragraph.
- `docs/divergences.md`: the `update (command line)` row.

## Tasks

### Task 1: the update command builds in its own folder

Deliverable: `update()` follows the repository URL, prepares and recovers the update folder, decides from the record file, checks out the latest commit, runs the installer from the update folder, and writes the record. Spec: Steps 1 to 5, "The messages that are gone", "Code layout", "Tests", Decisions 1 to 6.

Files: `crates/koopagit-proc/src/update.rs`.

Interfaces produced, in prose:
- `Env` gets `xdg_cache_home` (an optional OS string, read from `XDG_CACHE_HOME`).
- A function that gives the update folder from `Os` and `Env`, or the "cannot find a folder" error.
- A function that gives the source URL and the checkout that gave it, from the candidate list and a reader function for a checkout's origin. It falls back to the KoopaGit URL with no checkout.
- A pure `decide` that takes "build path equals update folder", the trimmed record text (optional) and the latest hash, and returns up to date, or install with the heading line to print.
- A build-folder check that takes the build path, the running binary and `Os`. `installer_command` takes the update folder as source and no longer checks the build folder.
- A function that prepares the update folder and returns the latest full hash. It runs steps 1 to 6 of Step 3, recovering once by removing `.git`. A second function checks out `FETCH_HEAD` and cleans, with the same one recovery.
- `run()` and `update(os, env, build_dir, exe)` keep their signatures.
- Removed: `Checkout`, `Commits`, `refusal`, `read_checkout`, `read_commits`, `pending_marker`, `PENDING`, `not_found`, and the `Refuse`, `Reinstall`, `FastForward` variants.

Tests, first: the pure functions (folder per `Os`, URL choice, every row of the decision table, the build-folder check, installer commands), then the update-folder tests against a bare origin (missing, behind, untracked and ignored files, damaged `.git` file, garbage `HEAD`, stale `index.lock`, parent repository untouched), then the whole-command tests on Unix with a stand-in `install.sh` (feature branch with extra commit, changes, staged change and stash; detached HEAD; up to date; failed then retried install; build path that does not exist with `KOOPAGIT_SRC`).

### Task 2: uninstallers and documentation

Deliverable: both uninstallers remove the update folder, and the README and divergences text describe the new behaviour. Spec: "Uninstall", "Documentation", Decision 7.

Files: `install.sh`, `install.ps1`, `README.md`, `docs/divergences.md`.

Interfaces: none. `sh -n install.sh` must pass. The uninstallers have no automated tests (spec "Tests").

## Spec walk

Goal and "What changes for the user": Task 1. Steps 1 to 5 and "The messages that are gone": Task 1. Uninstall and Documentation: Task 2 (the doc comment at the top of `update.rs` is in Task 1). Code layout and Tests: Task 1. Decisions 1 to 6: Task 1. Decision 7: Task 2. Each task leaves the app shippable: Task 1 changes the command alone, and Task 2 only adds cleanup and text.
