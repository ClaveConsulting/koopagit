# `koopagit update` for a prebuilt installation

Issue: #159

## Goal

A `koopagit-proc` built by the release workflow updates itself from the latest release. The
release workflow builds with `KOOPAGIT_PREBUILT=1`. For such a binary, `koopagit update` does not
look for a checkout. It downloads the installer from `main` and runs it with `--update`
(`-Update` on Windows). That installer is not in a checkout, so it picks the prebuilt method. It
stops early, with `KoopaGit is already up to date (<version>).`, when the installed version is
already the latest release.

A binary built without the marker (a build from source) keeps #67's flow, unchanged.

This is Task 6 of `docs/superpowers/plans/2026-12-11-releases-prebuilt-binaries-from-a-releas.md`
(#75). It builds exactly what Part 1 "The prebuilt marker", Part 4 and Decision 11 of
`docs/superpowers/specs/2026-12-10-releases-prebuilt-binaries-from-a-releas-design.md` say. Those
decisions are settled and are not reopened here.

The only file that changes is `crates/koopagit-proc/src/update.rs`.

Out of scope: the README, CHANGELOG and `docs/divergences.md` text about prebuilt updates. Task 7
of the same plan writes them.

## What is there today

Line numbers are from commit 0a2fab2.

- `run()` (`update.rs:481-496`) finds the running binary (`current_exe`, canonicalized, without the
  Windows `\\?\` prefix) and calls `update(Os::current(), &Env::current(), &build_checkout(), &exe)`.
  An `Err(msg)` is printed as `error: <msg>`, with exit status 1.
- `update()` (`update.rs:500-577`) is #67's flow: find the source, refuse a binary in a build
  folder, prepare the update folder, compare with the record of the last install
  (`<update folder>/.git/koopagit-installed`), and run the installer from the update folder.
  The record took the place of #67's first "pending marker"
  (`docs/superpowers/specs/2026-12-11-koopagit-update-get-the-latest-main-itse-design.md`).
- `installer_command(os, src, exe, bin_dir)` (`update.rs:236-277`) gives the installer run for a
  build from source. It refuses a macOS binary outside `KoopaGit.app` with
  `koopagit update only updates KoopaGit.app; this koopagit runs from <exe>.`, through
  `apps_folder` (`update.rs:221-232`).
- `command_folder(&search_dirs(env), exe, read)` (`update.rs:279-306`) finds the macOS `koopagit`
  command's folder. `log_path(os, env)` (`update.rs:309-325`) gives the installer's log.
- `install.sh` treats the script's folder or the **current folder** as a checkout when it holds
  `Cargo.toml` and `crates/koopagit-proc/` (`install.sh:543-553`). `install.ps1` does the same
  (`install.ps1:806-807`). A checkout means a build from source.
- `install.sh --update` in prebuilt mode keeps `$bin_dir` from `KOOPAGIT_BIN_DIR`
  (`prebuilt_bin_dir`, `install.sh:854-860`). It prints `KoopaGit is already up to date
  (<version>).` and exits with status 0 when the installed version is the release's
  (`install.sh:1527-1534`). `install.ps1 -Update -Dest <folder>` does the same for Windows.
- `tempfile` is only a dev-dependency of `koopagit-proc`.

## The prebuilt marker

```rust
/// Set by the release workflow (`KOOPAGIT_PREBUILT=1`) for a prebuilt release binary.
const PREBUILT: bool = matches!(option_env!("KOOPAGIT_PREBUILT"), Some(v) if !v.is_empty());
```

The marker counts when the variable is set and not empty, as the installers read their own
variables. Cargo tracks variables read by `option_env!`, so it rebuilds the crate when the
variable changes. Nothing else reads the marker.

`run()` chooses the flow (Decision 1):

```rust
let result = match exe {
    Ok(exe) if PREBUILT => update_prebuilt(Os::current(), &Env::current(), &exe),
    Ok(exe) => update(Os::current(), &Env::current(), &build_checkout(), &exe),
    Err(e) => Err(format!("cannot find the running koopagit: {e}")),
};
```

`update()` and everything it calls stay as they are.

## The installer run

### Constants

```rust
/// The installers on `main`, as the README's install commands download them.
fn installer_url(os: Os) -> &'static str
```

| `Os` | URL |
|---|---|
| `Macos`, `Linux` | `https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.sh` |
| `Windows` | `https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.ps1` |

The two URLs are `const` strings. `installer_url` picks one by `Os`.

### `prebuilt_installer(os, exe, bin_dir, file) -> Result<Installer, String>`

`exe` is the running binary, canonicalized. `bin_dir` is the macOS `koopagit` command's folder,
when found, and is ignored on Linux and Windows. `file` is the downloaded installer. The result
uses #67's `Installer` struct (program, arguments, added environment):

| `Os` | Program | Arguments | Environment added |
|---|---|---|---|
| `Macos` | `sh` | `<file> --update` | `KOOPAGIT_APPS_DIR=<folder holding KoopaGit.app>`, then `KOOPAGIT_BIN_DIR=<bin_dir>` when `bin_dir` is `Some` |
| `Linux` | `sh` | `<file> --update` | `KOOPAGIT_BIN_DIR=<folder of exe>` |
| `Windows` | `powershell.exe` | `-NoProfile -ExecutionPolicy Bypass -File <file> -Update -Dest <folder of exe>` | none |

- On macOS, a binary outside `KoopaGit.app` is refused with #67's error,
  `koopagit update only updates KoopaGit.app; this koopagit runs from <exe>.`.
- "The folder of `exe`" is `exe.parent()`, and `exe` itself when it has no parent, as
  `installer_command` does for Windows.
- The result is a `Result` because of the macOS refusal (Decision 2).
- `prebuilt_installer` and `installer_command` may share a private helper. `installer_command`'s
  results do not change, and #67's tests stay as they are.

### `download_command(os, file) -> Installer`

The `curl` run, in the same struct, so it is tested without a network:

| `Os` | Program | Arguments |
|---|---|---|
| `Macos`, `Linux` | `curl` | `-fsSL <installer_url(os)> -o <file>` |
| `Windows` | `curl.exe` | `-fsSL <installer_url(os)> -o <file>` |

The environment added is empty. Windows 10 has included `curl.exe` since version 1803.

### The downloaded file's name

`install.sh` on macOS and Linux, `install.ps1` on Windows: the last part of the URL.
`installer_script(os, folder)` (`update.rs:201-206`) already gives these names, and is reused.

## `update_prebuilt(os, env, exe) -> Result<(), String>`

The steps, in order:

1. Print `Checking the latest KoopaGit release...`.
2. On macOS, find the command folder as #67 does:
   `command_folder(&search_dirs(env), exe, |f| std::fs::read_to_string(f).ok())`. On Linux and
   Windows, `None`.
3. Make a new temporary folder with `new_temp_folder(&std::env::temp_dir())` (Decision 3). The
   file is `installer_script(os, &temp_folder)`.
4. `prebuilt_installer(os, exe, bin_dir, &file)`. On `Err`, remove the temporary folder and return
   the error. Nothing has been downloaded.
5. Run `download_command(os, &file)` with its output captured (`Command::output`).
   - When curl cannot start, or exits with a status other than 0, remove the temporary folder and
     return `Err("cannot download <url>\n<curl's output>")`. `run()` prints this as
     `error: cannot download <url>` followed by curl's output on the next lines.
   - Curl's output is its stderr, then its stdout, with trailing whitespace trimmed. When curl
     cannot start, it is `cannot run <program>: <reason>`. When the output is empty, the message
     is `cannot download <url>` with no second line.
6. Run the installer: `Command::new(program).args(args).envs(env)`, with inherited stdin, stdout
   and stderr (`Command::status`), and wait for it.
   - The current folder is the temporary folder. The installer treats the current folder as a
     checkout when it holds `Cargo.toml` and `crates/koopagit-proc/`. A person who runs
     `koopagit update` inside a KoopaGit clone would otherwise get a build from source.
   - The rest of the environment is inherited. So `KOOPAGIT_VERSION` still pins a release, as the
     installers document it.
7. Remove the temporary folder (`remove_dir_all`), whatever the installer did. A failure to
   remove it is ignored.
8. When the installer exited with status 0, return `Ok(())` and print nothing more. The installer
   has printed "already up to date" or its own result.
9. Otherwise, as #67 does:
   - When the installer could not start, print `error: cannot run <program>: <reason>` to stderr.
   - Return #67's error, `the update failed. The installer's log is at <log>. Run koopagit update
     again to retry.` `<log>` is `log_path(os, env)`, or `unknown` when it is `None`. `run()`
     prints it with `error: ` in front, and exits with status 1.

This flow does not:

- look for a source checkout or read `KOOPAGIT_SRC`;
- refuse a binary in a build folder (`check_build_folder`). The checkout a release binary was
  built from is the release workflow's, not one on this machine;
- use the update folder, or read or write #67's record. A failed update leaves the old version
  installed, so the next run finds that the versions differ and installs again (Decision 12 of
  the releases spec).

## Tests

Unit tests in `update.rs`'s `tests` module, written before the code:

- `prebuilt_installer_for_macos`: `exe` `/Applications/KoopaGit.app/Contents/MacOS/koopagit-proc`,
  `file` `/tmp/x/install.sh`. With `bin_dir` `Some("/home/u/bin")`: program `sh`, arguments
  `[/tmp/x/install.sh, --update]`, environment `[KOOPAGIT_APPS_DIR=/Applications,
  KOOPAGIT_BIN_DIR=/home/u/bin]`. With `None`: only `KOOPAGIT_APPS_DIR`.
- `prebuilt_installer_refuses_a_macos_binary_outside_koopagit_app`: the three paths of #67's
  `a_macos_binary_outside_koopagit_app_is_refused` give #67's error.
- `prebuilt_installer_for_linux`: `exe` `/home/u/.local/bin/koopagit-proc`, `file`
  `/tmp/x/install.sh`, `bin_dir` `None`: program `sh`, arguments `[/tmp/x/install.sh, --update]`,
  environment `[KOOPAGIT_BIN_DIR=/home/u/.local/bin]`. A `bin_dir` of `Some(..)` changes nothing.
- `prebuilt_installer_for_windows`: `exe` `C:\Program Files\KoopaGit\koopagit-proc.exe`, `file`
  `C:\Temp\x\install.ps1`: program `powershell.exe`, arguments `[-NoProfile, -ExecutionPolicy,
  Bypass, -File, C:\Temp\x\install.ps1, -Update, -Dest, C:\Program Files\KoopaGit]`, no
  environment.
- `the_installer_urls`: each `Os` gives the URL of the table above.
- `the_download_command`: `curl` on macOS and Linux and `curl.exe` on Windows, with
  `-fsSL <url> -o <file>`.
- `new_temp_folder_takes_a_name_that_is_free`: in a `tempfile` folder `base`, where
  `koopagit-update-<process id>` already exists, two calls give two new, empty folders, neither
  of them the one that existed.

Paths are built with `Path::join` or compared as `PathBuf`s, as #67's tests do, so the tests pass
on every platform. #67's tests stay as they are. `update_prebuilt` itself downloads from GitHub,
so no test calls it.

The build ends with `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and
`cargo test` passing on the workspace. A build with `KOOPAGIT_PREBUILT=1 cargo build -p
koopagit-proc` must also compile without warnings.

## To-dos

None.

## Decisions

### Decision 1: Where does the prebuilt branch start?

- **In `run()`, which calls a new `update_prebuilt()` instead of `update()`.** `update()` stays
  #67's flow, whatever the marker says.
- **At the start of `update()`, as the releases spec's Part 4 words it.** #67's tests call
  `update()`. A `KOOPAGIT_PREBUILT=1 cargo test` would then send those tests to GitHub.

**Recommended:** in `run()`.
**Chosen:** in `run()`.
**Why:** a person sees the same behaviour either way. The tests of #67's flow then do not depend on
how the test binary was built, and the prebuilt flow has a function of its own.

### Decision 2: What does `prebuilt_installer` return?

- **`Result<Installer, String>`.** The macOS refusal of a binary outside `KoopaGit.app` is part of
  it, as in `installer_command`.
- **`Installer`, as the issue writes it.** The caller would check `apps_folder` first and pass the
  apps folder in, so the signature would change anyway.

**Recommended:** `Result<Installer, String>`.
**Chosen:** `Result<Installer, String>`.
**Why:** the macOS `KOOPAGIT_APPS_DIR` comes from the binary's path, and a path outside
`KoopaGit.app` has no answer. Keeping the refusal inside the pure function puts it under test,
next to #67's.

### Decision 3: How is the temporary folder made?

- **With the standard library.** `new_temp_folder(base) -> Result<PathBuf, String>` makes
  `<base>/koopagit-update-<process id>` with
  `std::fs::create_dir`. When that name exists, it tries `-1`, `-2` and so on, up to 100
  tries, then stops with `error: cannot create a temporary folder in <base>: <reason>`.
  `create_dir` fails on a name that exists, so the update never writes into a folder that someone
  else made.
- **With the `tempfile` crate as a regular dependency.** It is already in the workspace and the
  lock file. It changes `crates/koopagit-proc/Cargo.toml`, which the issue leaves alone.

**Recommended:** the standard library.
**Chosen:** the standard library.
**Why:** the issue names `update.rs` as the only file. The folder lives for one run and the code
removes it on every path, so it needs nothing from `tempfile` beyond a unique, new name. The name
follows `install.ps1`'s `koopagit-download-<PID>`.

### Decision 4: Which folder does the installer run in?

- **The temporary folder.**
- **The folder `koopagit update` was started in**, as for any child process.

**Recommended:** the temporary folder.
**Chosen:** the temporary folder.
**Why:** both installers build from source when the current folder is a KoopaGit checkout. A
prebuilt installation updated from inside a clone would then turn into a build from source, which
needs Rust and does not match what the person installed.
