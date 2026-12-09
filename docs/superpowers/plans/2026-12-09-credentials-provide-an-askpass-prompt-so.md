# Plan: askpass prompt for HTTPS and SSH credentials (#46)

**Goal:** git and ssh started from a KoopaGit dialog ask the user for credentials through a
KoopaGit prompt window, instead of failing at once.

**Spec:** `docs/superpowers/specs/2026-12-09-credentials-provide-an-askpass-prompt-so-design.md`

## Drift

- None that changes the design. The tree matches the spec's account: `Git::command` in
  `crates/koopagit-core/src/git_cli.rs` sets `GIT_TERMINAL_PROMPT=0` and a null stdin, the
  launcher sets `KOOPAGIT_GIT` after loading settings in `crates/koopagit-proc/src/main.rs`,
  `InputDialog` in `files.slint` is the model for the new window, and `msgbox::ask_default`
  gives a Yes / No box whose window close answers `None`.
- The spec names `msgbox::ask`; the build uses `msgbox::ask_default` with default 0, which is the
  same call (`ask` forwards to it with 0). Yes is the default either way.

## Global constraints

- Variables set when the helper is known: `GIT_ASKPASS=p`, `SSH_ASKPASS=p`, `GIT_ASK_YESNO=p`,
  `SSH_ASKPASS_REQUIRE=force`. They replace the environment's values. No `DISPLAY`.
- `GIT_TERMINAL_PROMPT=0` and `stdin(Stdio::null())` stay on every command.
- Launcher variable: `KOOPAGIT_ASKPASS` (`ASKPASS_ENV`). Unset or empty means no askpass in
  `Git::new`. The launcher fills it only when it is unset; a user's value, even empty, is kept.
- Default prompt: `Enter your OpenSSH passphrase:`. Checks, ignoring case, in order:
  `(yes/no` is HostKey, `Should I try again?` is Retry, else Text masked unless it lacks `pass`.
- Output table (spec Part 1): Text+Text(s) gives `s\n`, 0; Text+Cancel gives nothing, 1;
  HostKey+Yes gives `yes`, 0; HostKey+No/Cancel gives `no`, 0; Retry+Yes gives nothing, 0;
  Retry+No/Cancel gives nothing, 1.
- Titles: `KoopaGit - git CLI stdin wrapper` (text box), `KoopaGit - Git CLI stdin wrapper`
  (host key), `KoopaGit - Git CLI yes/no wrapper` (retry).
- Window failure: stderr gets `koopagit-askpass: <error>`, exit 1.
- The typed text goes to stdout only: never stderr, a log, a file or the settings. `run` clears
  the dialog's `value` before hiding it. No length limit. No wiping crate.
- The text box's size and position are not remembered.

## File list

- `crates/koopagit-core/src/git_cli.rs`: `ASKPASS_ENV`, the `askpass` field, `with_askpass`, the
  four variables in `Git::command`, and the core tests.
- `crates/koopagit-ui/ui/askpass.slint` (new): the `AskPassDialog` component.
- `crates/koopagit-ui/ui/dialogs.slint`: exports `AskPassDialog`.
- `crates/koopagit-dialogs/src/askpass.rs` (new): `DEFAULT_PROMPT`, `PromptKind`, `classify`,
  `Reply`, `output`, `run`, `helper_path`, and their tests.
- `crates/koopagit-dialogs/src/lib.rs`: declares the `askpass` module.
- `crates/koopagit-askpass/Cargo.toml`, `crates/koopagit-askpass/src/main.rs` (new): the thin
  helper binary.
- `Cargo.lock`: the new workspace member.
- `crates/koopagit-proc/src/main.rs`: sets `KOOPAGIT_ASKPASS` at start-up.
- `install.sh`, `install.ps1`, `integrations/macos/build.sh`, `integrations/macos/README.md`,
  `integrations/nautilus/README.md`, `integrations/nautilus/install.sh`, `README.md`: build,
  copy, install and remove `koopagit-askpass` wherever `koopagit-merge` is.
- `docs/divergences.md`: the four askpass divergences under "Remote operations".

## Tasks

### Task 1: git gets the askpass variables

Deliverable: `Git::command` sets the four askpass variables when a helper path is known, and
builds today's command otherwise.

Spec: Part 2 (`git_cli.rs`), "How the build checks it" (the four `koopagit-core` tests).

Files: `crates/koopagit-core/src/git_cli.rs`.

Produces: `pub const ASKPASS_ENV: &str = "KOOPAGIT_ASKPASS"`; `Git::with_askpass(self,
Option<PathBuf>) -> Self`; `Git::new` reads `KOOPAGIT_ASKPASS` (empty or unset is `None`).

Tests: `askpass_sets_the_prompt_variables`, `no_askpass_leaves_the_command_as_before`,
`git_reads_credentials_from_the_askpass_program` and `cancelled_askpass_fails_with_gits_error`
(both `cfg(unix)`, real git, a script in a temp dir, `-c credential.helper=`, piped stdin set
after `command` returns).

### Task 2: the askpass helper and its window

Deliverable: a `koopagit-askpass` binary that shows the prompt window or the Yes / No question,
prints the answer to stdout and exits with the spec's code, packaged next to `koopagit-proc`.

Spec: Part 1 (all of it), Part 3 (packaging), Divergences, "How the build checks it" (the three
`koopagit-dialogs` tests and the snapshot look).

Files: `askpass.slint`, `dialogs.slint`, `askpass.rs`, dialogs `lib.rs`, the new crate,
`Cargo.lock`, the packaging files, `docs/divergences.md`.

Produces: `koopagit_dialogs::askpass::{DEFAULT_PROMPT, PromptKind, classify, Reply, output, run,
helper_path}`. `helper_path() -> Option<PathBuf>` is used by task 3. `classify(&str) ->
PromptKind`, `output(&PromptKind, Reply) -> (Vec<u8>, u8)`, `run(&str) -> u8`.

Tests: `classify_matches_sshaskpass`, `output_matches_the_table`,
`helper_path_is_none_without_the_binary`. Then a `KOOPAGIT_SNAPSHOT` picture of the text box for
a `Password for ...` prompt, looked at by eye.

### Task 3: the launcher points git at the helper

Deliverable: `koopagit-proc` sets `KOOPAGIT_ASKPASS` to `askpass::helper_path()` at start-up
when it is unset, so every git process the dialogs start can prompt.

Spec: Part 2 (`koopagit-proc/src/main.rs`).

Files: `crates/koopagit-proc/src/main.rs`.

Produces: nothing for later tasks. The decision is a small pure function (the current value of
`KOOPAGIT_ASKPASS` and the helper path in, the value to set out) with a unit test, so the rule
"a user's value, even empty, is kept" is checked without touching the process environment.

## Spec coverage

- Goal 1, 2, 3: tasks 1 (variables), 2 (window and answers), 3 (wiring).
- Goal 4 (nothing kept): task 2 (`run` writes only to stdout, clears `value`), and task 1's
  test that stderr does not hold the password.
- Goal 5 (unchanged without credentials): task 1 (`None` builds today's command; the terminal
  variable and null stdin stay).
- Part 3 and Divergences: task 2.
