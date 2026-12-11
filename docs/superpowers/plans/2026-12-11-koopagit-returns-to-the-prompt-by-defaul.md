# Task plan: koopagit returns to the prompt by default (--wait to block)

**Goal:** a dialog command typed in a terminal opens its dialog and returns to the prompt at once,
and `--wait` (`/wait`) keeps today's blocking behaviour.

**Spec:** `docs/superpowers/specs/2026-12-11-koopagit-returns-to-the-prompt-by-defaul-design.md`

## Drift

- `Invocation::to_args` writes the parameters in key order (a `BTreeMap`), with the paths placed
  before the first key after `path`. The spec says `/wait` comes "at the end, where `to_args` puts
  it". That holds for every test the spec names (no key in them sorts after `wait`), so the tests
  expect `/wait` last. A key that sorts after `wait` (`/wc`) would come after it; nothing depends
  on the order.
- No other drift: `main.rs`, `cli.rs`, `process.rs`, `actions.rs`, `lib.rs`, `pick.rs` and
  `svn.rs` match the spec's account.

## Global constraints

- Detach only after parsing: help, version, usage errors and `koopagit update` stay in the
  terminal with clap's status. The binary stays a console program (no `windows_subsystem`).
- Windows uses `CREATE_NO_WINDOW` (`0x0800_0000`), never `DETACHED_PROCESS`.
- Unix uses `libc::setsid()` in `pre_exec`, with a `// SAFETY:` comment.
- Start failure text: `koopagit: could not start the dialog: <exe>: <error>` on stderr, the same
  text without `koopagit: ` in an error box with caption `KoopaGit`, exit status 1.
- `--wait` help text: `Wait until the dialog closes, and exit with its status`.
- Top-level `after_help` reads exactly as the spec's `cli.rs` section gives it.
- `koopagit-core` gets `libc = "0.2"` only under `[target.'cfg(unix)'.dependencies]`.
- Every change ends with `cargo fmt --all --check`, clippy with `-D warnings` and
  `cargo test --workspace --locked`, plus clippy for `x86_64-pc-windows-msvc`.

## File list

- `crates/koopagit-core/src/process.rs`: new `spawn_background` and its private Unix and Windows
  helpers (the Windows doc comment moves here from the shell).
- `crates/koopagit-core/Cargo.toml`, `Cargo.lock`: `libc` for Unix.
- `crates/koopagit-shell/src/actions.rs`: `spawn_detached` calls `spawn_background`; `launch`
  adds `/wait`; tests expect `/wait`.
- `crates/koopagit-dialogs/src/lib.rs`: new `launcher_command`; `spawn_launcher` and
  `spawn_launcher_then` use it.
- `crates/koopagit-dialogs/src/pick.rs`: `launcher_picker` uses `launcher_command`.
- `crates/koopagit-dialogs/src/svn.rs`: the rebase start uses `launcher_command`.
- `crates/koopagit-proc/src/cli.rs`: the global `--wait` option, `after_help`, tests.
- `crates/koopagit-proc/src/detach.rs` (new): `detach(exe, invocation)` and its test.
- `crates/koopagit-proc/src/main.rs`: `detaches`, the detach step, the start-failure report.
- `README.md`, `docs/divergences.md`, `docs/architecture.md`, `CHANGELOG.md`: the documentation
  the spec's "Documentation" section lists.

## Tasks

### Task 1: background starts in the core

Deliverable: `koopagit_core::process::spawn_background` starts a program with closed standard
streams, in its own session on Unix and with a hidden console on Windows, and the shell helper
uses it.

- Spec sections: "Code changes / `crates/koopagit-core/src/process.rs`", the first bullet of
  "`crates/koopagit-shell/src/actions.rs`", "Tests / `process.rs` (core)".
- Files: `process.rs`, core `Cargo.toml`, `Cargo.lock`, `actions.rs` (spawn helper only).
- Produces: `pub fn spawn_background(cmd: &mut Command) -> io::Result<()>`, which spawns and drops
  the child, returning the spawn error.

### Task 2: KoopaGit's own starts pass /wait

Deliverable: `koopagit-shell invoke launch` and the four starts inside the dialogs add `/wait`, so
they keep waiting on the dialog once the launcher detaches by default.

- Spec sections: the `launch` bullet of "`crates/koopagit-shell/src/actions.rs`",
  "`crates/koopagit-dialogs/src/lib.rs` and the internal starts of the launcher", Decision 3,
  "Tests / `actions.rs` (shell)" and "Tests / `lib.rs` (dialogs)".
- Files: `actions.rs` (`launch` and its tests), dialogs `lib.rs`, `pick.rs`, `svn.rs`.
- Produces: `pub fn launcher_command(invocation: &Invocation) -> std::process::Command` in
  `koopagit_dialogs`. Today's launcher ignores the `wait` key, so this task is shippable alone.

### Task 3: the launcher detaches unless --wait

Deliverable: `koopagit <command>` and `koopagit /command:...` start a copy of the launcher with
`/wait` and exit 0; `--wait` and `/wait` run the command in the same process; the docs describe
it.

- Spec sections: Goal, "How the launcher runs now", "`crates/koopagit-proc/src/main.rs` and a new
  module `detach.rs`", "`crates/koopagit-proc/src/cli.rs`", "Errors after the detach",
  "Documentation", Decisions 1, 4, 5, 6 and 7, "Tests / `cli.rs`", "Tests / `detach.rs`",
  "Tests / `main.rs`".
- Files: `cli.rs`, `detach.rs`, `main.rs`, `README.md`, `docs/divergences.md`,
  `docs/architecture.md`, `CHANGELOG.md`.
- Produces: `detach::detach(exe: &Path, invocation: &Invocation) -> io::Result<()>` and
  `fn detaches(invocation: Option<&Invocation>) -> bool` in `main.rs`.

## Spec coverage

- Goal, "How the launcher runs now", Decisions 1, 4, 5, 6, 7: Task 3.
- `process.rs`, Decision 2: Task 1.
- `actions.rs`: Task 1 (spawn helper) and Task 2 (`launch`).
- Dialogs `lib.rs` and the internal starts, Decision 3: Task 2.
- `main.rs`, `detach.rs`, `cli.rs`, "Errors after the detach", "Documentation": Task 3.
- Tests: each with the task of its code. Verification: after Task 3.
- To-dos: none.
