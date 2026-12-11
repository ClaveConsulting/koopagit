# Make CI on main pass again after #146

Issue: #154

## Goal

The CI run on `main` passes again. The job that fails is **clippy + test (windows-latest)**
(run https://github.com/ClaveConsulting/koopagit/actions/runs/48749432677). Its clippy step
stops before the tests run. Nothing else changes: no behaviour, no workflow, no other test.

## What fails

#146 (`docs/superpowers/specs/2026-12-11-koopagit-update-get-the-latest-main-itse-design.md`)
added test helpers in the `tests` module of `crates/koopagit-proc/src/update.rs`. The tests that
run the stand-in `install.sh` carry `#[cfg(unix)]`, as `assert_installed_in_the_update_folder`
does. The helpers that only those tests use do not. On Windows the tests are compiled out, the
helpers are unused, and `cargo clippy --workspace --all-targets --locked -- -D warnings` stops
with five `dead_code` errors:

1. the field `user` of `struct Fixture` (line 987);
2. the methods `env`, `folder`, `exe`, `runs` and `installer_exit` of `impl Fixture`
   (lines 1051–1076);
3. `struct Snapshot` (line 1191);
4. `fn snapshot` (line 1200);
5. `fn user_work` (line 1228).

The same five errors show on Linux with
`cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-msvc -- -D warnings`
(the `x86_64-pc-windows-msvc` target is installed on this machine). The same command with no
`--target` passes on Linux, and so does `cargo fmt --all --check`. The Windows run stops at
`koopagit-proc`, so it does not yet show whether another crate, or #147 (pull request #153,
merged on top), has a Windows-only error. The build finds out by running it again after the fix.

## Code changes

Only `crates/koopagit-proc/src/update.rs`, inside its `tests` module:

- `#[cfg(unix)]` on the methods `env`, `folder`, `exe`, `runs` and `installer_exit`.
- `#[cfg(unix)]` on `struct Snapshot`, `fn snapshot` and `fn user_work`.
- `#[cfg(unix)]` on the field `user` of `Fixture`, and on the `user,` line of the struct
  expression at the end of `Fixture::new`. The local `user` path and the `git clone` into it stay
  on every platform: the clone is cheap, and the local stays used, so it raises no warning.

The tests that do run on Windows (`a_missing_update_folder_is_made_at_origin_main`,
`a_folder_that_is_behind_is_moved_and_cleaned_but_keeps_ignored_files`,
`a_damaged_folder_recovers_and_keeps_target`,
`a_folder_inside_a_git_repository_gets_its_own_git_folder`,
`a_failed_fetch_stops_after_one_retry`) use only `Fixture::new`, `url`, `push`, `origin_main`,
`root` and `sync`. Those stay on every platform.

## Verification

- On Linux: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`
  and `cargo test --workspace --locked` pass.
- On Linux, for the Windows target:
  `cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-msvc -- -D warnings`
  passes. This is the check that the fix removes the CI failure. If it names an error in
  another crate, the build fixes that error the same way, with the smallest change that keeps
  the code's behaviour.
- The Windows tests cannot run on Linux. The pull request's **clippy + test (windows-latest)**
  job runs them. The clippy step failed before they ran on `main`, so a Windows-only test
  failure in the five git-state tests above may show up for the first time there. If it does,
  the fix after red CI fixes that test in the same pull request.

## Out of scope

- Changing `.github/workflows/ci.yml`. The Windows job already runs on every pull request; the
  workflow needs no change.
- Making the `#[cfg(unix)]` update tests run on Windows. They run `install.sh` through a shell,
  which #146 settled as Unix-only in its tests.

## To-dos

None.

## Decisions

### Decision 1: How are the Unix-only helpers kept out of the Windows build?

- **`#[cfg(unix)]` on each helper.** Eight items and one field get the attribute. This is the
  pattern the module already uses for `assert_installed_in_the_update_folder` and the Unix tests.
- **A `#[cfg(unix)] mod` for the Unix tests and their helpers.** One attribute, but the tests
  and helpers move, which makes a larger diff and changes the test names in the output.
- **`#[cfg_attr(not(unix), allow(dead_code))]` on each helper.** The helpers still compile on
  Windows, but the code says "allow dead code", which hides a real unused helper later.

**Recommended:** `#[cfg(unix)]` on each helper.
**Chosen:** `#[cfg(unix)]` on each helper.
**Why:** it follows the module's own pattern, keeps the diff small, and leaves `dead_code`
switched on, so the next unused helper is still caught.

### Decision 2: How is the fix checked before the pull request?

- **Windows-target clippy on Linux.** `cargo clippy … --target x86_64-pc-windows-msvc` shows
  the exact five errors today and no error after the fix.
- **Only the Linux checks.** They pass today, so they cannot show the fix works.

**Recommended:** Windows-target clippy on Linux, in addition to the Linux checks.
**Chosen:** Windows-target clippy on Linux, in addition to the Linux checks.
**Why:** it reproduces the CI failure locally, so the build knows the fix removes it before CI
runs.
