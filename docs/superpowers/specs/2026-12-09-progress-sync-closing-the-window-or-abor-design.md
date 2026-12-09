# Progress / Sync: closing the window or Abort stops git and everything it started

Issue: #35

## Goal

A git operation that runs in the progress dialog (`crates/koopagit-dialogs/src/progress.rs`) or
in the Sync dialog (`crates/koopagit-dialogs/src/sync.rs`) is never orphaned or half-killed:

1. The title-bar close while git runs is an Abort, as in TortoiseGit. The window closes only
   after git and every process it started have exited and git has been reaped.
   `progress::run` never returns while its git process is alive. Today the close hides the
   window and the caller carries on: the post-push hook runs while the push is in flight
   (`push.rs`), `git daemon` keeps running with no window (`extras.rs`), and clone, stash,
   checkout and submodule update are cut off in the middle.
2. Abort stops the whole process tree. Git runs in its own process group (Unix) or Job Object
   (Windows). On Unix, Abort sends SIGTERM to the group first, so git can remove `index.lock`
   and its ref locks, and sends SIGKILL after a grace period. Helpers (`git-remote-https`,
   `ssh`, `index-pack`, the sub-clones of `submodule update`, hooks) do not survive an Abort,
   and do not keep the dialog running by holding its pipes open.
3. There is no moment between `spawn()` and the child being stored in which Abort sets the flag
   but kills nothing.
4. The Sync dialog gives the same guarantees, and a running operation can be aborted there.

## Upstream behaviour this follows

Read in TortoiseGit `src/TortoiseProc/ProgressDlg.cpp`, `SyncDlg.cpp` and
`src/Resources/TortoiseProcENG.rc` (master):

- **Progress dialog.** `IDD_GITPROGRESS` has `PUSHBUTTON "Abort",IDCANCEL` and
  `DEFPUSHBUTTON "Close",IDOK`. `OnClose` (the title-bar close) enables IDCANCEL and calls the
  base `OnClose`, which MFC routes to `OnCancel`. Escape while running reaches IDCANCEL too:
  `PreTranslateMessage` turns Escape into Enter only when Abort is disabled.
- **`CProgressDlg::OnCancel`** (Abort, Escape and the title-bar close):
  - It sets `m_bAbort`. When the command has already finished (`m_bDone`), it closes the dialog
    at once.
  - When a git process exists and the `ConfirmKillProcess` setting is on, it asks
    `IDS_PROC_CONFIRMKILLPROCESS` ("The process is still running.\nAre you sure to abort?")
    with Yes/No. "No" returns, and the dialog stays open with git running.
  - It sends Ctrl+C (`GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0)`) and waits up to 10 s for git.
    Then it kills the process tree (`KillProcessTree`, `TerminateProcess` on each process).
  - It waits up to 10 s for git and 5 s for the worker thread. Then the dialog closes
    (`CResizableStandAloneDialog::OnCancel()`).
- **`RunCmdList`** starts no further command once `m_bAbort` is set.
- **`CSyncDlg::OnCancel`** does the same: confirm when `ConfirmKillProcess` is on, Ctrl+C,
  a 10 s wait, `CProgressDlg::KillProcessTree`, and then the dialog closes. The Sync dialog has
  no Abort button. Its Close button (IDOK) is disabled while a command runs
  (`EnableControlButton(false)`). Escape and the title-bar close reach `OnCancel`.

So in both dialogs, aborting a running command stops git and then closes the window. A "No" to
the confirmation is the only way the window stays open.

## Design

### A shared runner: `crates/koopagit-dialogs/src/gitrun.rs`

Both dialogs today have their own copy of the spawn, read and wait loop. A new module
`gitrun` replaces both copies. It has no Slint dependency, so it is unit-tested directly. The
platform code lives in two submodules, `gitrun/unix.rs` behind `#[cfg(unix)]` and
`gitrun/windows.rs` behind `#[cfg(windows)]`, per CLAUDE.md. Shared code never names a
platform.

**`Runner`** is a cloneable handle (`Arc<Mutex<Slot>>` inside) shared by the job thread and the
UI thread. One `Runner` serves one job: the progress dialog makes one per job, and the Sync
dialog makes one per Pull/Fetch/Push run. Its abort flag is never reset.

- `Runner::new()`: grace period of 10 s, the wait upstream gives git after Ctrl+C.
- `Runner::with_grace(grace: Duration)`: for tests.
- `run(&self, cmd: Command, push: impl Fn(&str) + Send + Sync + 'static) -> RunResult`: runs
  one command to the end, on the calling (job) thread. It streams stdout and stderr through
  `crate::output::spawn_reader` into `push`. It returns one of:
  - `RunResult::Exited(Option<i32>)`: the exit code, `None` when a signal ended it.
  - `RunResult::NotStarted`: the runner was aborted before this command started.
  - `RunResult::SpawnFailed(io::Error)`.
- `abort(&self)`: never blocks, and a second call does nothing.
- `is_aborted(&self) -> bool`.

**The slot** holds `aborted: bool` and `tree: Option<Tree>`, where `Tree` is the platform's
handle for signalling the whole process tree (the group id on Unix, the Job Object handle on
Windows). The `std::process::Child` itself stays with the job thread, so `abort` never waits on
it.

**`run`, step by step:**

1. Lock the slot. When `aborted` is set, unlock and return `NotStarted`. Otherwise set
   stdout/stderr to piped, spawn the command into a new tree (below), store its `Tree` in the
   slot, and take the two pipes. Unlock. Spawning under the lock closes the gap of Goal 3: an
   `abort` either runs before the spawn (and the command never starts) or after the tree is
   stored (and it signals the tree).
2. Start one reader per pipe and join both. A pipe reaches end of file only when every process
   that holds it has exited or closed it.
3. Wait for the git process to exit **without reaping it**. On Unix this is
   `waitid(P_PID, pid, WEXITED | WNOWAIT)` (retried on `EINTR`), so the pid, and with it the
   process group id, stays reserved while the process is a zombie. On Windows it is
   `WaitForSingleObject` on the process handle; the open handles keep the ids reserved.
4. Lock the slot. When `aborted` is set, kill the tree hard (SIGKILL to the group, or
   `TerminateJobObject`). This removes any helper that ignored SIGTERM and does not hold the
   pipes. Then clear `tree` and unlock.
5. Reap with `child.wait()` and return `Exited(code)`.

No signal is ever sent after step 4 clears `tree`. Until then git is at least a zombie, so the
group id cannot belong to anyone else.

When git exits normally but a process it started keeps a pipe open, step 2 waits for it, and
the dialog stays running. Abort still works then: the tree is still stored, and the signal
reaches that process. A process that leaves the group or job on purpose (a daemon that calls
`setsid`, such as `git credential-cache--daemon`) is not stopped. It is not part of the
operation.

**`abort`, step by step:**

1. Lock the slot. When `aborted` is already set, return. Set it.
2. When `tree` is stored, stop it gently: on Unix, SIGTERM to the group (`kill(-pgid,
   SIGTERM)`). On Windows, terminate the job at once (see below).
3. Unlock, and start a short-lived thread. It sleeps for the grace period, then locks the slot
   and, when `tree` is still stored, kills it hard (SIGKILL to the group). The thread holds only
   a clone of the `Runner`, so it ends by itself when the dialog is gone.

**Unix (`gitrun/unix.rs`).** A new tree is `Command::process_group(0)` (std,
`std::os::unix::process::CommandExt`, stable since 1.64), so git leads a new group whose id is
its pid. Every process git starts joins that group unless it changes its group itself. Signals
go through `libc::kill` with the negated group id; `ESRCH` is ignored.

**Windows (`gitrun/windows.rs`).** A new tree is a Job Object. So that git cannot start a
helper before it is in the job:

1. Spawn git with `CREATE_SUSPENDED` added through `std::os::windows::process::CommandExt::
   creation_flags`. `Git::command` sets no creation flags today, so nothing is lost.
2. `CreateJobObjectW`, then `AssignProcessToJobObject` with the child's handle.
3. Resume git's only thread. Find it with `CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD)` and
   the entry whose `th32OwnerProcessID` is the child's pid, then call `OpenThread` with
   `THREAD_SUSPEND_RESUME` and `ResumeThread`.

When a step fails, the child is killed and reaped, and `run` returns `SpawnFailed` with that
error. The job is created without `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so a crash of KoopaGit
leaves git running on Windows, as on Unix. Both gentle and hard stop are
`TerminateJobObject(job, 1)`. Windows has no SIGTERM, and upstream's Ctrl+C needs a console
that the dialogs do not have, so there is no gentle step (see `docs/divergences.md` below). The
job handle is closed when the `Tree` is dropped.

**Dependencies.** `crates/koopagit-dialogs/Cargo.toml` gains
`[target.'cfg(unix)'.dependencies] libc = "0.2"` and
`[target.'cfg(windows)'.dependencies] windows-sys = { version = "0.61", features = [
"Win32_Foundation", "Win32_Security", "Win32_System_JobObjects", "Win32_System_Threading",
"Win32_System_Diagnostics_ToolHelp"] }`. Both versions are already in `Cargo.lock`
(libc 0.2.190, windows-sys 0.61.2). The build commits the updated `Cargo.lock`, because the
verify command runs with `--locked`.

### Asking before aborting: `ConfirmKillProcess`

The setting already has its row on Settings > Advanced ("Confirm to kill running git process",
`ConfirmKillProcess`, default off), but nothing reads it yet. Both dialogs now read it with
`Settings::load_default().bool("ConfirmKillProcess", false)` each time an abort is requested, so
a change in the Settings dialog applies to the next abort.

When it is on and a command runs, the abort request shows
`msgbox::ask_async("KoopaGit", "The process is still running.\nAre you sure to abort?",
&["Yes", "No"], ...)`, with "No" as the Escape button as for every Yes/No box. While the
question is open, git keeps running and nothing else changes.

- "Yes": the abort goes ahead. When the command finished while the question was open, the
  window closes, as upstream's `OnCancel` does when `m_bDone` is set.
- "No", or the question closed: nothing happens. When the command finished meanwhile, the
  dialog shows its result as usual.

A second abort request while the question is open does nothing.

### Progress dialog

**One abort request for three inputs.** The Abort button, Escape while running and the
title-bar close while running all call one function on the UI thread, `request_abort`:

1. When the job is not running, close the window (as Close does).
2. When an abort is already under way or a confirmation is open, do nothing.
3. Otherwise ask when `ConfirmKillProcess` is on (above). Then set `aborting` on the dialog and
   call `runner.abort()`.

`dlg.window().on_close_requested` returns `HideWindow` when the job is not running. Otherwise it
calls `request_abort` and returns `KeepWindowShown`.

**`progress.slint`:**

- A new `in property <bool> aborting`. The Abort button is disabled while `aborting` is set, so
  a person sees that the request was taken.
- `DialogKeys` gets `cancel-enabled: true`, and `cancel => { if (root.running) { root.abort(); }
  else { root.close-dialog(); } }`. Enter keeps doing nothing while running.
- The comment above `keys` says that Escape is Abort while git runs, and Close after.

**The job.** `Shared` drops `child` and `aborted` and holds the job's `Runner`. `run_commands`
calls `runner.run(job.git.command(args), ...)` per command line. It stops before the next command
when the runner is aborted (`NotStarted` and `is_aborted()`). It keeps writing the command line
first and the "Success" / "git did not exit cleanly (exit code N)" line with the timing after
each command that ran, as today.

**The end of an aborted job.** The job thread's final closure on the UI thread does what it does
today: it removes the refresh timer and calls the `on_done` callback with `false`. When the
runner was aborted, it then hides the window instead of showing the result and post-command
buttons. This is upstream's Abort: the dialog closes after git is stopped. The "Aborted" status
text goes away, since the window never shows it.

**`progress::run` never returns early.** `start_inner` also returns the job thread's
`JoinHandle`. After `window::run` returns, `run` calls `runner.abort()` when the job thread has
not finished (the event loop can end for reasons outside this dialog) and joins the thread.
Only then does it read `success` and return. `progress::start` callers keep their behaviour:
the window stays shown until the job has ended, and `on_done` fires after git has been reaped.

### Sync dialog

**State.** `State` gains `job: Option<(Runner, JoinHandle<()>)>`, set by `run_git` and cleared
by its final closure. `run_git` builds a new `Runner` per call, and its thread runs each command
line through `runner.run(...)` with the output buffer's `push_str`, as above. The
"Success" / "git did not exit cleanly (exit code N)" lines stay as today.

**Aborting.** Sync gets the same `request_abort` steps as the progress dialog, with the
`ConfirmKillProcess` question:

- `sync.slint` gains `callback abort()` and `in property <bool> aborting`.
  `DialogKeys` gets `cancel-enabled: true`, and
  `cancel => { if (root.running) { root.abort(); } else { root.close-dialog(); } }`. Enter
  keeps doing nothing while running. The comment "Sync has no abort" is replaced by one that
  says Escape aborts a running command and closes the dialog.
- `dlg.window().on_close_requested` returns `HideWindow` when nothing runs. Otherwise it calls
  `request_abort` and returns `KeepWindowShown`.
- The Close button stays disabled while running, as upstream's IDOK is. No Abort button is
  added: upstream has none.

**The end of an aborted run.** The final closure sets the output and `running` false as today.
When the runner was aborted, it drops the parked `done` and `refresh` closures without calling
them, so no follow-up question or second command starts, and hides the window.

**`sync::run`.** After `window::run` returns, when `State.job` is still set, it calls
`runner.abort()` and joins the thread before it saves the settings and returns.

### A test seam in the core

`koopagit_core::git_cli::Git` gains `pub fn with_exe(exe: impl Into<PathBuf>, workdir: impl
Into<PathBuf>) -> Git`, so a test can run a shell script as "git" without setting the
process-wide `KOOPAGIT_GIT` variable, which other tests in the same binary would see.
`compat_args` asks for a version only for the `checkout`, `reset` and `remote` command lines it
rewrites, so a `-c <script>` line is passed to the shell unchanged.

### Docs

- `docs/divergences.md`:
  - The Sync row of the keyboard table loses "Escape aborts a running command" from the
    upstream column and "Escape does nothing while git runs" from the KoopaGit column, and its
    reason no longer says "no abort". The Shift-click part stays.
  - A new bullet in the "Remote operations" section, **Abort in the progress and Sync
    dialogs**: upstream sends
    Ctrl+C, waits up to 10 s, then terminates the process tree. KoopaGit on Unix sends SIGTERM
    to git's process group, waits up to 10 s, then sends SIGKILL. On Windows it terminates
    git's Job Object at once. Reason: KoopaGit's dialogs have no console to send Ctrl+C
    through, and on Unix SIGTERM is the signal git cleans up its lock files on.
- `docs/spec/spec-keyboard.md` §3.5: the sentence "Both dialogs disable Esc while running" is
  wrong for `CProgressDlg`. It becomes: "In `CProgressDlg`, Esc while running is Abort; when
  finished, Esc is converted to Enter on the focused Close button." The `CGitProgressDlg`
  rows stay.

### What does not change

- What callers get back: `progress::run` returns `false` after an abort, as today. `push.rs`
  still runs the post-push hook after it, now only once git has exited.
- The output buffer, the 100 ms refresh timer and the Sync log clearing from #25.
- The Rebase dialog and any other code that runs git without these two dialogs.

### Tests

In `crates/koopagit-dialogs/src/gitrun.rs` (unit tests, no Slint). The Unix tests are
`#[cfg(unix)]` and use `/bin/sh`. Each checks that a pid is gone by polling `kill(pid, 0)` for
`ESRCH` for up to 5 s, since an orphaned grandchild is reaped by init a moment after it dies.

- **Abort ends a child and its grandchild.** The command is
  `sh -c 'sleep 60 & echo $!; wait'`. The test waits until `push` has received the grandchild's
  pid, calls `abort()` from another thread, and checks that `run` returns within 3 s and that
  the grandchild's pid is gone.
- **SIGTERM is escalated.** The command is `sh -c 'trap "" TERM; sleep 60 & echo $!; wait'`
  (an ignored signal is inherited by `sleep`), with `Runner::with_grace(200 ms)`. After
  `abort()`, `run` returns within 3 s and the grandchild's pid is gone.
- **A grandchild that holds the pipes does not outlive an abort.** The command is
  `sh -c '(sleep 60; :) & echo $!; exit 0'`: git's stand-in exits at once while the grandchild
  keeps stdout open. The test checks that `run` has not returned after 300 ms, then calls
  `abort()` and checks that `run` returns within 3 s and the grandchild is gone.
- **Abort before the spawn starts nothing.** `abort()`, then `run` on
  `sh -c 'touch <tmp>/ran'`, returns `NotStarted`, and the file does not exist.
- **A normal run.** `sh -c 'echo out; echo err >&2; exit 3'` returns `Exited(Some(3))`, and
  `push` received both lines.
- **Windows** (`#[cfg(windows)]`): `cmd /c ping -n 60 127.0.0.1` is ended by `abort()` within
  3 s. This checks the job and the suspended start; CI runs it on `windows-latest`.

In `crates/koopagit-dialogs/tests/` (headless Slint, Unix only):

- **Close while running waits for git** (a new file `progress_abort.rs`, or in
  `keyboard_remote.rs` next to the progress test). A `ProgressJob` uses
  `Git::with_exe("/bin/sh", tmp)` and one command line
  `["-c", "echo $$ > <tmp>/pid; sleep 60 & echo $! >> <tmp>/pid; wait"]`. It starts with
  `progress::start` and an `on_done` that records the time. The test spins until the pid file
  holds two pids, dispatches `WindowEvent::CloseRequested`, and checks at once that the window
  is still visible and `on_done` has not fired. Then it spins until `on_done` fires and checks
  that the window is hidden and that both pids are gone.
- **Escape is Abort while running.** `progress_escape_waits_for_git_then_closes` in
  `keyboard_remote.rs` changes: Escape while running calls `abort` once and not `close-dialog`;
  Enter while running still does nothing; after `running` is false, Escape and Enter close as
  today. The test is renamed `progress_escape_aborts_while_running_then_closes`.
- **Sync Escape while running aborts.** `sync_enter_and_escape_close_unless_running` changes the
  same way: Escape while running calls `abort`; Enter while running does nothing.

## To-dos

None.

## Decisions

### Decision 1: What does the title-bar close do while git runs?

- **Refuse the close.** The window stays, and the person uses Abort.
- **Treat it as Abort, then close the window once git is stopped and reaped.**

**Recommended:** treat it as Abort, then close.
**Chosen:** treat it as Abort, then close.
**Why:** this is upstream: `CProgressDlg::OnClose` and the Sync dialog's close both reach
`OnCancel`, which kills git and then closes the dialog.

### Decision 2: Does Abort close the progress window, or keep it open with "Aborted"?

- **Close it after git is stopped**, as upstream's `OnCancel` does.
- **Keep it open** with the output and the "Aborted" status, as KoopaGit does today.

**Recommended:** close it after git is stopped.
**Chosen:** close it after git is stopped.
**Why:** CLAUDE.md makes TortoiseGit the spec, and upstream's Abort, Escape and title-bar close
are one function that ends the dialog. One path for all three also keeps the code simple.

### Decision 3: What does Escape do while git runs?

- **Abort**, in both dialogs, as upstream's IDCANCEL does.
- **Nothing**, as KoopaGit does today.

**Recommended:** Abort.
**Chosen:** Abort.
**Why:** in upstream, Escape while running reaches `OnCancel` in both dialogs (spec-keyboard
§3.5 lists "Esc / Abort while running", and divergences.md already records that Sync's Escape
aborts upstream). It is also Sync's only key to abort, since upstream has no Abort button there.
The `ConfirmKillProcess` question guards against an Escape by mistake.

### Decision 4: How does Sync offer an abort?

- **Escape and the title-bar close, with no new button**, as upstream.
- **A new Abort button** in the button row.

**Recommended:** Escape and the title-bar close.
**Chosen:** Escape and the title-bar close.
**Why:** `IDD_SYNC` has no Abort button, and additions beyond TortoiseGit are out of scope.

### Decision 5: Is `ConfirmKillProcess` honoured?

- **Yes**: ask "The process is still running.\nAre you sure to abort?" (Yes/No) before an
  abort when the setting is on.
- **No**: leave the existing settings row without effect.

**Recommended:** yes.
**Chosen:** yes.
**Why:** upstream asks in both `OnCancel` functions, and KoopaGit already shows the setting, so
leaving it dead would be a silent difference.

### Decision 6: How is the process tree stopped on Unix?

- **SIGTERM to git's process group, then SIGKILL after 10 s.**
- **SIGINT to the group** (closer to upstream's Ctrl+C), then SIGKILL after 10 s.
- **SIGKILL at once.**

**Recommended:** SIGTERM, then SIGKILL after 10 s.
**Chosen:** SIGTERM, then SIGKILL after 10 s.
**Why:** git removes its lock files on SIGTERM as on SIGINT, the issue asks for SIGTERM, and
10 s is the wait upstream gives git after Ctrl+C. SIGKILL at once would leave `index.lock`
behind.

### Decision 7: How is the process tree stopped on Windows?

- **A Job Object, assigned while git is suspended, terminated at once on Abort.**
- **A Job Object assigned after a normal start.** Simpler, but a helper started in the first
  moments escapes the job.
- **Walk the process tree with Toolhelp and terminate each process**, as upstream's
  `KillProcessTree` does.

**Recommended:** a Job Object, assigned while git is suspended.
**Chosen:** a Job Object, assigned while git is suspended.
**Why:** the issue names the Job Object, a job catches every descendant without a race, and a
tree walk misses processes whose parent has already exited. There is no gentle step, because
the dialogs have no console to send Ctrl+C through; this is recorded in `docs/divergences.md`.

### Decision 8: Where does the process code live?

- **A new `gitrun` module in `koopagit-dialogs`, shared by both dialogs**, with `unix` and
  `windows` submodules.
- **In `koopagit-core`**, next to `git_cli`.
- **Fix each dialog's own loop separately.**

**Recommended:** a shared `gitrun` module in `koopagit-dialogs`.
**Chosen:** a shared `gitrun` module in `koopagit-dialogs`.
**Why:** CLAUDE.md keeps the core free of OS dependencies, and both callers live in the dialogs
crate, as `output.rs` from #25 does. One loop means the spawn race and the pipe handling are
fixed once.

### Decision 9: How does the runner avoid signalling a reused process id?

- **Wait for exit without reaping (`waitid` with `WNOWAIT`), clear the stored tree, then reap.**
- **Reap first, then clear the stored tree.** Leaves a short moment in which a signal could
  reach a reused group id.

**Recommended:** wait without reaping, clear, then reap.
**Chosen:** wait without reaping, clear, then reap.
**Why:** while git is a zombie its group id cannot be reused, so every signal the runner sends
reaches only git's own group. It also lets an aborted run sweep the group with SIGKILL before
the reap.
