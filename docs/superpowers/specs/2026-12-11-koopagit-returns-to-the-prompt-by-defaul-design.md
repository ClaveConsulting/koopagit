# koopagit returns to the prompt by default (--wait to block)

Issue: #164

## Goal

A dialog command typed in a terminal (`koopagit log`, `koopagit /command:commit /path:.`) opens
the dialog and returns to the prompt at once, with status 0, on Windows, macOS and Linux. Closing
the terminal does not close the dialog. This matches TortoiseGitProc, which cmd.exe does not wait
for because it is a GUI program.

`--wait` (upstream spelling `/wait`) keeps today's behaviour: the command blocks until the dialog
closes and exits with the dialog's status.

What stays in the terminal, as today:

- `-h`, `--help`, `help <command>`, `-V`, `--version` and every usage error of the subcommand
  syntax print there and exit with clap's status.
- `koopagit update` runs there and opens no window.

Out of scope:

- The Start Menu shortcuts for Settings and About on Windows, which may flash a console window
  because `koopagit-proc` is a console program. That is a separate item. The binary stays a
  console program (no `windows_subsystem = "windows"`), because that would lose the terminal
  output above.
- A terminal on Windows that puts its processes in a job object that kills them when it closes.
  KoopaGit does not try to break away from such a job.

## How the launcher runs now

`crates/koopagit-proc/src/main.rs`, `main`, after the `koopagit update` branch and before
`koopagit_dialogs::platform::init()`:

1. The arguments are parsed as today: the subcommand syntax with `cli::parse` (help, version and
   usage errors exit there), or the upstream syntax with `Invocation::parse`.
2. The launcher **detaches** when it has an `Invocation` and the invocation has no `wait` key
   (`!invocation.has("wait")`). Detaching means:
   - It starts its own executable (`std::env::current_exe()`) again with the arguments
     `invocation.with_switch("wait").to_args()`. That is always the upstream syntax, so a
     subcommand command line reaches the copy as `/command:<name> ... /wait`. `to_args` and
     `parse` round-trip every invocation (spec of #99, "Escaping on output"), including paths
     that are not UTF-8.
   - The copy is started with `koopagit_core::process::spawn_background` (below): standard input,
     output and error closed, in its own session on Linux and macOS, with `CREATE_NO_WINDOW` on
     Windows. The copy keeps the current directory and the environment, so relative paths and
     `KOOPAGIT_*` variables still work.
   - When the start succeeds, the launcher exits with status 0 at once. It opens no window.
   - When the start fails (Decision 5), the launcher prints
     `koopagit: could not start the dialog: <exe>: <error>` on standard error, then calls
     `koopagit_dialogs::platform::init()` and shows the same text, without the `koopagit: `
     prefix, in an error message box with caption `KoopaGit`. It exits with status 1.
3. Otherwise the launcher runs the command in its own process, exactly as today. This is the case
   for:
   - an invocation with `/wait` or `--wait` (the started copy, internal callers, and a person who
     asked to wait);
   - an upstream command line that `Invocation::parse` refuses. Its message box shows in the
     launcher's own process and the command exits 1 when the box closes, as today (Decision 4).

Everything the started copy does is today's code path: the `Debug` box, `/urlhandler:`, the git
and config checks, repository discovery and its error boxes, the dialog, and the notice to the
file managers at the end. The `Debug` box shows the copy's arguments, which are in the upstream
syntax and end with `/wait`.

`/urlhandler <url>` with no `/command:` detaches too. `Invocation::parse` gives it the command
`about`, and the copy replaces it with the clone invocation before it looks up the command, as
today.

The `wait` key is the launcher's own. No dialog reads it. An invocation a dialog copies and
starts again keeps it, which only makes that start wait, as internal starts do anyway.

## Code changes

### `crates/koopagit-core/src/process.rs`

A new public function:

```rust
/// Starts `cmd` in the background, detached from the caller's terminal: ...
pub fn spawn_background(cmd: &mut Command) -> io::Result<()>
```

- It sets standard input, output and error to `Stdio::null()`.
- On Windows it sets the creation flag `CREATE_NO_WINDOW` (`0x0800_0000`) and not
  `DETACHED_PROCESS`. The doc comment of today's `hide_console` in
  `crates/koopagit-shell/src/actions.rs` moves here with the code: Windows ignores
  `CREATE_NO_WINDOW` when both are set, and every console program the child starts (git) would
  then open its own window.
- On Linux and macOS it makes the child the leader of a new session: `CommandExt::pre_exec` with a
  closure that calls `libc::setsid()` and returns `Err(io::Error::last_os_error())` when it
  returns -1. The `unsafe` block has a `// SAFETY:` comment: `setsid` is async-signal-safe and
  the closure allocates nothing. A new session has no controlling terminal, so the hangup the
  kernel sends when the terminal closes does not reach the child, and neither does Ctrl+C.
- It spawns the command and drops the `Child`. It does not hand the child to `reap`: every caller
  is a short-lived process (the launcher that exits next, the `koopagit-shell` helper) or
  Explorer on Windows, where an exited child leaves no zombie. This is what the shell's
  `spawn_detached` does today.
- The Unix and Windows parts are two private functions behind `#[cfg(unix)]` and
  `#[cfg(windows)]`, each with an empty counterpart for the other platforms, as `hide_console`
  is today.

`crates/koopagit-core/Cargo.toml` gets `libc = "0.2"` under `[target.'cfg(unix)'.dependencies]`.
`libc` is in `Cargo.lock` already (`koopagit-dialogs` uses it), so only the lock file's
dependency list for `koopagit-core` changes, and the build commits it. `libc` is the C library
binding, not a GUI or OS-integration dependency, so the core keeps the architecture rule
(Decision 2).

The existing `spawn_detached` (with the reaper thread) stays as it is. Its callers are
long-lived dialogs that open browsers, editors and tools.

### `crates/koopagit-shell/src/actions.rs`

- `spawn_detached` becomes `koopagit_core::process::spawn_background(Command::new(exe).args(args))`.
  The local `hide_console` and its comment are removed (they moved to the core). The merge
  viewer and the clipboard patch keep using `spawn_detached`, so they also start in their own
  session on Linux and macOS. That changes nothing a person sees.
- `launch` adds the `wait` switch to the invocation before it starts the launcher:
  `let inv = inv.with_switch("wait");` before `use_pathfile`. The dialog then runs in the process
  the helper started, and no second copy is started (Decision 3). The menu JSON and the `invoke`
  arrays do not change; only the launcher's arguments do.

### `crates/koopagit-dialogs/src/lib.rs` and the internal starts of the launcher

A new public function in `lib.rs`:

```rust
/// The launcher (this executable) with `invocation` and `/wait`, so it runs the
/// command in the process it starts and does not start a copy of itself.
pub fn launcher_command(invocation: &Invocation) -> std::process::Command
```

It uses `std::env::current_exe()`, falling back to `koopagit-proc` as today, and the arguments
`invocation.clone().with_switch("wait").to_args()`. These four starts use it in place of their
own `Command::new(exe).args(inv.to_args())`:

| Where | What it does with the launcher | Why `/wait` matters |
|---|---|---|
| `lib.rs`, `spawn_launcher` | Starts it and does not wait (post-command buttons, menu actions inside dialogs). | Without it, every start would run two processes. |
| `lib.rs`, `spawn_launcher_then` | Waits for it to exit, then refreshes the calling dialog. | Without it, the refresh would run at once, before the user closed the dialog. |
| `pick.rs`, `launcher_picker` | Waits for it to exit, then reads `/outfile:`. | Without it, the file would be read before the user picked anything. |
| `svn.rs`, the rebase in `svnrebase` | Waits for the Rebase dialog and uses its status. | Without it, the status would always be 0 and the stash question would come at once. |

No other code starts `koopagit-proc`. The Explorer DLL, the Nautilus extension and the Finder
host all go through `koopagit_shell::actions::invoke_with`, so the change to `launch` covers them.

### `crates/koopagit-proc/src/main.rs` and a new module `detach.rs`

- `detach.rs` holds `pub fn detach(exe: &Path, invocation: &Invocation) -> io::Result<()>`. It
  starts `exe` with `invocation.with_switch("wait").to_args()` through `spawn_background`. Taking
  `exe` as a parameter lets the tests start a stand-in program instead of the launcher.
- `main` calls it as "How the launcher runs now" says, with `std::env::current_exe()`. When
  `current_exe` fails, that error is the start failure.
- The `invocation` that the subcommand syntax or the upstream syntax gives is computed once, before
  the detach check, and the later code uses it. The code after the check keeps its order: the
  platform init, the temp purge thread, the settings, the `Debug` box, then the use of the
  invocation (or its parse error box).

### `crates/koopagit-proc/src/cli.rs`

- A global option on the top-level command: `Arg::new("wait").long("wait").global(true)
  .action(ArgAction::SetTrue)`, with the help text
  `Wait until the dialog closes, and exit with its status`. Being global, it works before and
  after the subcommand (`koopagit --wait log`, `koopagit log --wait`) and shows in every
  command's help (Decision 7).
- `invocation` adds `with_switch("wait")` when the flag is set.
- `after_help` of the top-level command reads:

  ```text
  The dialog opens and the command returns at once. Use --wait to wait until it closes.

  TortoiseGitProc's syntax is also accepted:
    koopagit /command:log /path:.

  See 'koopagit help <command>' for a command's options.
  ```

- `koopagit update --wait` is accepted and the flag does nothing there, since `update` always runs
  in the terminal.

## Errors after the detach

The started copy has no terminal. A problem it meets after the detach shows in a message box, as
every launcher error already does. A problem that stops the copy before it can open any window is
not shown: on Linux a missing windowing library (the hint from
`koopagit_dialogs::platform::linux::explain_missing_libraries`) or no display at all. The README
tells the reader to run the command again with `--wait` when nothing opens, so the message prints
in the terminal (Decision 6).

## Documentation

- **`README.md`, "Using KoopaGit".** After the code block, a paragraph:

  > A dialog command opens its dialog and returns to the prompt at once, like TortoiseGitProc.
  > Add `--wait` (`/wait` in TortoiseGitProc's syntax) to wait until the dialog closes; the
  > command then exits with status 0 when the dialog succeeded and 1 otherwise. Help, usage
  > errors and `koopagit update` always run in the terminal. If no dialog opens, run the command
  > again with `--wait` to see the error in the terminal.

  The code block gets one more line: `koopagit log --wait                   # wait until the dialog closes`.
- **`docs/divergences.md`**, a new row in the table that holds "Launcher name" and "Subcommand
  syntax", after "Subcommand syntax":

  | Area | TortoiseGit (Windows) | KoopaGit | Reason |
  |---|---|---|---|
  | Returning to the prompt | TortoiseGitProc is a GUI program, so cmd.exe returns to the prompt at once. It has no `/wait`. | The launcher is a console program. Without `/wait` (`--wait`) it starts a copy of itself with `/wait`, in its own session on Linux and macOS and with a hidden console on Windows, and exits with status 0. With `/wait` it runs the command itself and exits with the dialog's status. `koopagit-shell` and the dialogs always pass `/wait`. | A GUI program cannot print help, usage errors or `koopagit update` to the terminal. `/wait` keeps a way to wait for a dialog, which scripts and the dialogs need. |

- **`docs/architecture.md`**, step 2 of "Flow": "which starts `koopagit-proc` detached with
  TortoiseGitProc-compatible arguments (multiple paths via `/pathfile:`) and `/wait`".
- **`CHANGELOG.md`**, under `## [Unreleased]`, a `### Changed` entry: "A dialog command typed in a
  terminal returns to the prompt at once, and closing the terminal leaves the dialog open.
  `--wait` (`/wait`) waits until the dialog closes, as before."

## Tests

- **`cli.rs`**: `parse(["log", "--wait"])`, `parse(["--wait", "log"])` and
  `Invocation::parse(["/command:log", "/wait"])` all give an invocation with `has("wait")`, and the
  first equals the third. `parse(["log"])` has no `wait`. `koopagit log --help` text contains
  `--wait`. `update_takes_no_arguments` keeps passing (`parse(["update"])` has no `wait`).
- **`process.rs` (core)**: `spawn_background` returns `Ok` and the child keeps running after it
  returns. On Unix the child is `sh -c 'sleep 0.3; echo "$$ $(ps -o pgid= -p $$)" > <file>'`. The
  test checks that the file does not exist when the call returns, then waits up to 10 seconds for
  it, and checks that the two numbers are equal: the child leads its own process group, which
  `setsid` gives it. On Windows the child is `cmd /c` with a short `ping -n 2 127.0.0.1 > nul`
  before it writes the file; the test checks the same order without the group check. A missing
  program returns `Err`.
- **`detach.rs` (proc)**, Unix only, with a stand-in executable as `crates/koopagit-shell`'s
  `fake_exe` makes one: a shell script that sleeps 0.3 seconds, then writes its arguments,
  NUL-separated, to a file. `detach` returns `Ok` before the file exists, and the file then holds
  the invocation's upstream arguments with `/wait` (for `Invocation::new("log").with_paths(["a"])`:
  `/command:log\0/path:a\0/wait\0`). This is the issue's test that the detach path returns while
  the started copy keeps running.
- **`main.rs` (proc)**: a pure function `fn detaches(invocation: Option<&Invocation>) -> bool`
  decides step 2, and a test covers `None` (a parse error), an invocation without `wait` and one
  with it.
- **`actions.rs` (shell)**: the tests that read the stand-in launcher's arguments
  (`launch_passes_non_utf8_paths_byte_for_byte`, the Diff later tests and any other one that
  compares the arguments) expect `/wait` at the end, where `to_args` puts it.
- **`lib.rs` (dialogs)**: `launcher_command(&Invocation::new("log"))` has the arguments
  `["/command:log", "/wait"]`.

## Verification

`cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and
`cargo test --workspace --locked` pass. The Windows part is checked on Linux with
`cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-msvc -- -D warnings`
when that target is installed. By hand on Linux: `koopagit about` returns to the prompt with
status 0 and the About dialog stays open after the terminal window is closed;
`koopagit about --wait` returns only when the dialog closes.

## To-dos

None.

## Decisions

### Decision 1: How does the launcher stop holding the terminal?

- **Start a copy of itself with `/wait`, then exit.** One code path on every platform, and the
  parsing, help and `update` stay in the terminal.
- **Make the binary a GUI program** (`windows_subsystem = "windows"` on Windows). cmd.exe would
  not wait, but help, usage errors and `koopagit update` would print nowhere, and Linux and macOS
  would still wait.
- **Fork on Linux and macOS, and a copy only on Windows.** Windows has no fork, so there would be
  two mechanisms to build and test, and the forked child would need `unsafe` code of its own.

**Recommended:** start a copy of itself with `/wait`.
**Chosen:** start a copy of itself with `/wait`.
**Why:** it is the issue's suggestion, it works the same on the three platforms, and it keeps
every terminal output where it is today.

### Decision 2: Where does the code that detaches a process live?

- **A new `spawn_background` in `koopagit_core::process`, with `libc` on Unix.** The launcher and
  `koopagit-shell` share one function, and `setsid` gives a real new session.
- **The same function with `CommandExt::process_group(0)` instead of `setsid`.** No new
  dependency in the core, but the child keeps the terminal as its controlling terminal.
- **A module in `koopagit-proc` only.** `koopagit-shell` keeps its own copy of the Windows flags.

**Recommended:** `spawn_background` in the core, with `libc::setsid`.
**Chosen:** `spawn_background` in the core, with `libc::setsid`.
**Why:** the issue asks for `setsid` and for one shared function. The core is the only crate both
`koopagit-proc` and `koopagit-shell` depend on. `libc` is the C library binding, already in the
build through `koopagit-dialogs`, and not a GUI or OS-integration dependency.

### Decision 3: How do KoopaGit's own starts of the launcher avoid a second detach?

- **Each start passes `/wait`.** `koopagit-shell`'s `launch` and a new `launcher_command` in the
  dialogs, used by the four places that start the launcher.
- **An environment variable the launcher sets for its children.** One change, but a terminal a
  dialog opens would inherit it, so `koopagit log` typed there would block.

**Recommended:** each start passes `/wait`.
**Chosen:** each start passes `/wait`.
**Why:** it is explicit and testable, the issue asks for it in `koopagit-shell`, and three of the
four internal starts wait for the launcher's exit and would break without it.

### Decision 4: What happens to an upstream command line that does not parse?

- **The launcher shows the error box itself, as today, and exits 1.** The terminal waits while
  the box is open.
- **Start a copy anyway, which shows the box.** The original arguments would need `/wait` added
  without being parsed.

**Recommended:** show the error box in the launcher's own process.
**Chosen:** show the error box in the launcher's own process.
**Why:** the issue says to detach after parsing. Without an invocation there is nothing to start
again, and this error is rare and typed by a person who reads it.

### Decision 5: How does a failed start show its error?

- **Standard error, then an error message box, and status 1.** The terminal shows it, and a start
  from a shortcut, whose console closes, shows the box.
- **Standard error only.** A start without a terminal would show nothing.

**Recommended:** standard error, then a message box.
**Chosen:** standard error, then a message box.
**Why:** the issue asks for an error "in the terminal or in a message box", and printing first
keeps the text even when no window can open.

### Decision 6: What about errors the started copy meets before it can open a window?

- **Show nothing, and the README says to run the command with `--wait`.** The prompt returns at
  once.
- **The launcher waits about a second and reports a copy that exited with an error in that time.**
  Every command would then return a second late, and the launcher still could not show the
  copy's message.

**Recommended:** the README points to `--wait`.
**Chosen:** the README points to `--wait`.
**Why:** the issue asks for the prompt at once. These failures (a missing windowing library, no
display) happen on a machine that cannot open any dialog, and `--wait` shows their message.

### Decision 7: How is `--wait` added to the subcommand syntax?

- **One global option on the top-level command.** It works before or after the command name and
  shows in each command's help.
- **An option in each command's table entry.** About 60 edits, and `--wait` before the command
  name would be an error.

**Recommended:** one global option.
**Chosen:** one global option.
**Why:** it is one place to change, and the flag means the same thing for every command.
