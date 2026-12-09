# Plan: Progress / Sync — closing the window or Abort stops git and everything it started

**Goal:** Abort, Escape and the title-bar close in the progress and Sync dialogs stop git and
every process it started, and the window closes only after git has been reaped.

**Spec:** `docs/superpowers/specs/2026-12-09-progress-sync-closing-the-window-or-abor-design.md`

## Drift

- The spec says `compat_args` asks for a version only for `checkout`, `reset` and `remote`. The
  tree already does this, so nothing changes there; `Git::with_exe` is the only core change.
- `spawn_reader` takes `push: impl Fn(&str) + Send + 'static` (one per pipe). The runner wraps the
  caller's `push` in an `Arc` and hands each reader a clone; the spec's signature stays.
- Sync's final closure runs through `upgrade_in_event_loop` and cannot capture the `Rc` state.
  The thread-local that parks `done` and `refresh` also parks the state, so the closure can
  clear `State.job`.
- `abort` starts the grace-period thread only when a process tree is stored at that moment.
  Without a tree nothing can be signalled later (the next `run` returns `NotStarted`), so the
  thread would only sleep. This keeps `progress::run`'s defensive abort free of a stray thread.
- An aborted progress job reports `false` to `on_done` and from `progress::run`, also when the
  last command had already exited 0 when the abort came (spec "What does not change").

## Global constraints

- Grace period: 10 s (`Runner::new`); tests use `Runner::with_grace`.
- Unix: `process_group(0)`; Abort sends SIGTERM to `-pgid`, SIGKILL after the grace period;
  `ESRCH` ignored. Wait with `waitid(P_PID, pid, WEXITED | WNOWAIT)`, retried on `EINTR`.
- Windows: `CREATE_SUSPENDED`, `CreateJobObjectW`, `AssignProcessToJobObject`, resume through a
  Toolhelp thread snapshot; no `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`; stop is
  `TerminateJobObject(job, 1)`.
- Platform code only in `gitrun/unix.rs` (`#[cfg(unix)]`) and `gitrun/windows.rs`
  (`#[cfg(windows)]`).
- Dependencies: `libc = "0.2"` (unix), `windows-sys = "0.61"` with features `Win32_Foundation`,
  `Win32_Security`, `Win32_System_JobObjects`, `Win32_System_Threading`,
  `Win32_System_Diagnostics_ToolHelp` (windows). `Cargo.lock` is committed.
- Confirmation: setting `ConfirmKillProcess` (default false), read with
  `Settings::load_default()` at each abort request. Box title "KoopaGit", text
  "The process is still running.\nAre you sure to abort?", buttons "Yes", "No".
- Output lines stay: the command line before each command, then "Success" or
  "git did not exit cleanly (exit code N)" (progress adds the timing).
- No Abort button in Sync; Sync's Close stays disabled while running.

## File list

- `crates/koopagit-dialogs/src/gitrun.rs` — the `Runner`, `RunResult`, the slot, and the unit tests.
- `crates/koopagit-dialogs/src/gitrun/unix.rs` — process group spawn, signals, wait without reaping.
- `crates/koopagit-dialogs/src/gitrun/windows.rs` — Job Object spawn, terminate, wait.
- `crates/koopagit-dialogs/src/lib.rs` — declares `pub mod gitrun`.
- `crates/koopagit-dialogs/Cargo.toml`, `Cargo.lock` — the two target dependencies.
- `crates/koopagit-core/src/git_cli.rs` — `Git::with_exe`.
- `crates/koopagit-dialogs/src/progress.rs` — job via `Runner`, `request_abort`, close handling,
  `run` joins the job thread; the shared `ConfirmKillProcess` question.
- `crates/koopagit-ui/ui/progress.slint` — `aborting`, Escape is Abort while running.
- `crates/koopagit-dialogs/src/sync.rs` — `State.job`, `request_abort`, close handling, abort end.
- `crates/koopagit-ui/ui/sync.slint` — `abort` callback, `aborting`, Escape is Abort while running.
- `crates/koopagit-dialogs/tests/keyboard_remote.rs` — the two changed keyboard tests.
- `crates/koopagit-dialogs/tests/progress_abort.rs` — close while running waits for git (Unix).
- `docs/divergences.md`, `docs/spec/spec-keyboard.md` — the doc changes of spec "Docs".

## Tasks

### Task 1: the process runner

Deliverable: a Slint-free `gitrun::Runner` that runs one git command in its own process tree,
streams its output, and stops the whole tree on `abort`, with no spawn race.
Spec sections: "A shared runner", "Unix", "Windows", "Dependencies", "A test seam in the core",
"Tests" (the `gitrun.rs` unit tests), "Docs" (the new "Abort in the progress and Sync dialogs"
bullet in `docs/divergences.md`).
Files: `gitrun.rs`, `gitrun/unix.rs`, `gitrun/windows.rs`, `lib.rs`, `Cargo.toml`, `Cargo.lock`,
`git_cli.rs`, `docs/divergences.md`.
Interfaces: `Runner::new() -> Runner`, `Runner::with_grace(Duration) -> Runner`,
`Runner::run(&self, Command, impl Fn(&str) + Send + Sync + 'static) -> RunResult`,
`Runner::abort(&self)`, `Runner::is_aborted(&self) -> bool`; `Runner: Clone + Send + Sync`.
`RunResult::{Exited(Option<i32>), NotStarted, SpawnFailed(io::Error)}`.
`Git::with_exe(exe, workdir) -> Git`. The Windows half is checked with
`cargo check --target x86_64-pc-windows-msvc`; its test runs on CI.

### Task 2: the progress dialog's abort and close

Deliverable: in the progress dialog, Abort, Escape while running and the title-bar close while
running all go through one `request_abort` (with the `ConfirmKillProcess` question); the window
closes after git is reaped, and `progress::run` never returns while git runs.
Spec sections: "Asking before aborting", "Progress dialog", "Tests" (close while running waits
for git; Escape is Abort while running), "Docs" (`spec-keyboard.md` §3.5).
Files: `progress.rs`, `progress.slint`, `tests/keyboard_remote.rs`, `tests/progress_abort.rs`,
`docs/spec/spec-keyboard.md`.
Interfaces: `pub(crate) fn confirm_abort(asking: Rc<Cell<bool>>, proceed: impl FnOnce() + 'static)`
in `progress.rs`: asks the question when the setting is on and calls `proceed` on "Yes", or
calls it at once when the setting is off. Sync reuses it.

### Task 3: the Sync dialog's abort and close

Deliverable: in the Sync dialog, Escape while running and the title-bar close while running
abort the running command through the same steps; the window closes after git is reaped, and
`sync::run` joins a running job before it saves the settings.
Spec sections: "Sync dialog", "Tests" (Sync Escape while running aborts), "Docs" (the Sync row
of the keyboard table in `docs/divergences.md`).
Files: `sync.rs`, `sync.slint`, `tests/keyboard_remote.rs`, `docs/divergences.md`.

## Spec coverage

- Goal 1, 2, 3: Tasks 1 and 2. Goal 4: Task 3.
- Upstream behaviour: Tasks 2 and 3 (one `request_abort`, confirmation, close after stop).
- Decisions 1-5: Tasks 2 and 3. Decisions 6-9: Task 1.
- To-dos: none.
