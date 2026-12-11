# Plan: `koopagit update` for a prebuilt installation (#159)

## Goal

A `koopagit-proc` built with `KOOPAGIT_PREBUILT=1` updates itself by downloading and running the
installer from `main` with `--update` (`-Update` on Windows), while a build from source keeps
#67's flow unchanged.

## Spec

`docs/superpowers/specs/2026-12-11-koopagit-update-for-a-prebuilt-installat-design.md`. It cites
Part 1, Part 4 and Decision 11 of the releases spec, which are settled.

## Drift

None. The tree matches the spec's account of commit 0a2fab2. `tempfile` is a dev-dependency only,
and the build uses the standard library for the temporary folder (Decision 3), so no manifest
changes.

## Global constraints

- Only `crates/koopagit-proc/src/update.rs` changes. README, CHANGELOG and `docs/divergences.md` are Task 7 of the releases plan.
- The marker counts when `KOOPAGIT_PREBUILT` is set and not empty, read with `option_env!`.
- `run()` chooses the flow. `update()` and its callees stay as they are, and #67's tests stay as they are.
- First line printed: `Checking the latest KoopaGit release...`.
- URLs: `https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.sh` (macOS, Linux) and `.../install.ps1` (Windows).
- Download: `curl -fsSL <url> -o <file>` (`curl.exe` on Windows). A failure gives `cannot download <url>` plus curl's output, and removes the temporary folder.
- Installer: inherited stdin, stdout and stderr, current folder is the temporary folder, `KOOPAGIT_SRC` and the rest of the environment inherited.
- Failure of the installer gives #67's error with the log path, exit status 1. Status 0 prints nothing more.
- No lookup of a checkout, no build-folder check, no update folder, no record.
- Tests build paths with `Path::join` or compare `PathBuf`s so they pass on every platform.
- Finish with `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, and a warning-free `KOOPAGIT_PREBUILT=1 cargo build -p koopagit-proc`.

## File list

- `crates/koopagit-proc/src/update.rs`: the marker, the URL constants and `installer_url`, `download_command`, `prebuilt_installer`, `new_temp_folder`, `update_prebuilt`, the `run()` branch and the unit tests. A shared helper keeps the macOS refusal and the Windows installer arguments in one place with `installer_command`.

## Tasks

### Task 1: the prebuilt update flow

Deliverable: `koopagit update` in a prebuilt binary downloads the installer and runs it with `--update`, with the pure parts unit-tested first.

Spec sections: The prebuilt marker, The installer run, `update_prebuilt`, Tests, Decisions 1 to 4.

Files: `crates/koopagit-proc/src/update.rs`.

Produces: `installer_url(os)` giving a static string; `download_command(os, file)` giving an `Installer`; `prebuilt_installer(os, exe, bin_dir, file)` giving `Result<Installer, String>`; `new_temp_folder(base)` giving `Result<PathBuf, String>`; `update_prebuilt(os, env, exe)` giving `Result<(), String>`, called from `run()` when the marker is set.
