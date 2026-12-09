# Credentials: provide an askpass prompt so HTTPS and passphrase-protected SSH work from the file manager

Issue: #46

## Goal

A fetch, pull, push, sync or clone started from a KoopaGit dialog asks the user for credentials
instead of failing at once:

1. When git needs a username or a password (HTTPS, and no credential helper answered), a KoopaGit
   prompt window opens. Its answer goes to git.
2. When ssh needs a key passphrase or a password (no agent holds the key), the same prompt window
   opens. When ssh asks whether to trust an unknown host key, a Yes / No question opens.
3. Cancel, Escape or closing the window fails the operation cleanly. The progress output then
   shows git's own error, for example
   `fatal: could not read Username for 'https://example.com': terminal prompts disabled`.
4. Nothing typed into the prompt is logged, written to the progress output, or stored in
   KoopaGit's settings. (A credential helper the user configured in git may still store it. That
   is git's behaviour and the user's choice.)
5. Operations that need no credentials behave exactly as before. Git still never waits on a
   terminal: `GIT_TERMINAL_PROMPT=0` and the null stdin stay.

Out of scope: a KoopaGit credential store, the "Credential" settings page (still a stub), and a
bundled SSH client like TortoiseGitPlink.

## What TortoiseGit does

Read from `src/Git/Git.cpp` (`CGit::CheckMsysGitDir`) and `src/SshAskPass/` on TortoiseGit
`master`.

- **Environment.** Once per process, TortoiseGit sets these for every git process it starts. The
  helper is `SshAskPass.exe` next to the running TortoiseGit program:

  ```
  DISPLAY=:9999
  SSH_ASKPASS=<dir>\SshAskPass.exe
  GIT_ASKPASS=<dir>\SshAskPass.exe
  GIT_ASK_YESNO=<dir>\SshAskPass.exe
  SSH_ASKPASS_REQUIRE=force
  ```

  The values replace whatever the user's environment held.
- **The helper** takes the prompt as its command line. An empty prompt becomes
  `Enter your OpenSSH passphrase:`. It checks the prompt in this order, ignoring case:
  1. It contains `(yes/no`: a Yes / No question (ssh's unknown host key). It prints `yes` or `no`
     without a newline and exits 0 either way.
  2. It contains `Should I try again?`: a Yes / No question (Git for Windows, "Unlink of file
     failed"). It prints nothing and exits 0 for Yes, 1 for No.
  3. Otherwise a text box under the prompt, with OK and Cancel. The text is masked unless the
     prompt lacks `pass`, so `Username for ...` shows plain text and `Password for ...` or
     `Enter passphrase for key ...` is masked. OK prints the text and a newline, and exits 0.
     Cancel prints a newline and exits -1.
- **Titles.** The text box: `TortoiseGit - git CLI stdin wrapper`. The host-key question:
  `TortoiseGit - Git CLI stdin wrapper`. The retry question: `TortoiseGit - Git CLI yes/no wrapper`.
- **Storage.** Nothing is stored. The typed text is wiped from memory after use. The text box
  takes at most 255 characters.

## Part 1: the helper binary `koopagit-askpass`

A new crate, `crates/koopagit-askpass`, builds one binary, `koopagit-askpass`. Its `main.rs` stays
thin: it calls `koopagit_dialogs::platform::init()`, joins its arguments with spaces into the
prompt, and returns `ExitCode::from(koopagit_dialogs::askpass::run(&prompt))`.

### The logic: `crates/koopagit-dialogs/src/askpass.rs`

```rust
/// The prompt used when git or ssh passes none (SshAskPass `g_Promptphrase`).
pub const DEFAULT_PROMPT: &str = "Enter your OpenSSH passphrase:";

/// What the helper shows for a prompt.
pub enum PromptKind {
    /// ssh's unknown host key question ("(yes/no" in the prompt).
    HostKey,
    /// Git for Windows' "Should I try again?" question.
    Retry,
    /// A text box; `masked` unless the prompt lacks "pass".
    Text { masked: bool },
}

pub fn classify(prompt: &str) -> PromptKind

/// What the user did.
pub enum Reply { Text(String), Yes, No, Cancel }

/// The bytes to write to stdout and the exit code, for a prompt kind and a reply.
pub fn output(kind: &PromptKind, reply: Reply) -> (Vec<u8>, u8)

/// Shows the prompt, writes the answer to stdout and returns the exit code.
pub fn run(prompt: &str) -> u8

/// `koopagit-askpass` next to the running program, when that file exists.
pub fn helper_path() -> Option<PathBuf>
```

`classify` follows TortoiseGit's three checks in the same order, ignoring case. An empty or
all-whitespace prompt is replaced by `DEFAULT_PROMPT` before the checks, so it is masked.

`output` gives:

| Kind | Reply | stdout | Exit code |
| --- | --- | --- | --- |
| `Text` | `Text(s)` | `s` and `\n` | 0 |
| `Text` | `Cancel` | nothing | 1 |
| `HostKey` | `Yes` | `yes` | 0 |
| `HostKey` | `No` or `Cancel` | `no` | 0 |
| `Retry` | `Yes` | nothing | 0 |
| `Retry` | `No` or `Cancel` | nothing | 1 |

`run` shows the window for the kind, gets the reply, writes the bytes from `output` to stdout,
flushes, and returns the code. When the window cannot be created (Slint fails to start), it
writes `koopagit-askpass: <error>` to stderr and returns 1. Git shows this line in the progress
output, and it never holds what the user typed.

`helper_path` builds `koopagit-askpass` plus `std::env::consts::EXE_SUFFIX` in the directory of
`std::env::current_exe()`, and returns it only when the file exists.

### The windows

- **Text box.** A new Slint component, `AskPassDialog`, in a new file
  `crates/koopagit-ui/ui/askpass.slint`, exported from `dialogs.slint`. It has the properties
  `dialog-title`, `prompt`, `value` and `masked`, and the callbacks `ok` and `cancel`. From top to
  bottom: the prompt as word-wrapped text, one `LineEdit` (with `input-type: password` when
  `masked`), and a right-aligned row with "OK" (the default button) and "Cancel". It uses
  `KoopaWindow` and `DialogKeys` like `InputDialog`, so Enter is OK and Escape is Cancel. The
  title-bar close button is Cancel. The window opens centred, with the focus in the text field,
  and its size and position are not remembered. Title: `KoopaGit - git CLI stdin wrapper`.
  `run` calls `snapshot::arm` on it, so `KOOPAGIT_SNAPSHOT` renders it like other dialogs.
- **Yes / No questions.** The existing KoopaGit message box (`msgbox::ask`) with the buttons
  "Yes" and "No", Yes the default. Closing it counts as No. When the message box cannot open,
  `msgbox::ask` already writes the title and the prompt to stderr and answers `None`, which also
  counts as No. Titles:
  `KoopaGit - Git CLI stdin wrapper` for the host key, `KoopaGit - Git CLI yes/no wrapper` for
  the retry question. The text is the whole prompt, so the host key fingerprint shows.

### What is never kept

- The typed text goes to stdout only. Nothing in the helper writes it to stderr, a log, a file
  or the settings.
- After reading the text, `run` sets the dialog's `value` to an empty string before it hides the
  window. No crate for wiping memory is added. Slint keeps its own copies of the text, so wiping
  KoopaGit's copy would not make the text gone, and the process ends right after.
- The helper reads no settings except the theme, which `window::apply_theme` reads as every
  dialog does.

## Part 2: git is told about the helper

### `crates/koopagit-core/src/git_cli.rs`

- A new constant: `pub const ASKPASS_ENV: &str = "KOOPAGIT_ASKPASS";`.
- `Git` gets a field `askpass: Option<PathBuf>`. `Git::new` fills it from `KOOPAGIT_ASKPASS`, and
  an unset or empty value means `None`. A builder `pub fn with_askpass(self, askpass:
  Option<PathBuf>) -> Self` sets it, for tests.
- `Git::command`, when `askpass` is `Some(p)`, also sets:

  ```
  GIT_ASKPASS=p
  SSH_ASKPASS=p
  GIT_ASK_YESNO=p
  SSH_ASKPASS_REQUIRE=force
  ```

  These replace any values the environment held, as in TortoiseGit. When `askpass` is `None`,
  `Git::command` builds exactly the command it builds today.
- `GIT_TERMINAL_PROMPT=0` and `stdin(Stdio::null())` stay for every command. Git uses the askpass
  program before it would try the terminal, so the prompt still reaches the user. With
  `SSH_ASKPASS_REQUIRE=force`, ssh uses the askpass program even when a terminal exists.

### `crates/koopagit-proc/src/main.rs`

At start-up, next to where `KOOPAGIT_GIT` is set, the launcher sets `KOOPAGIT_ASKPASS` to
`askpass::helper_path()` when that is `Some` and `KOOPAGIT_ASKPASS` is not already set. A value
the user set, including an empty one, is kept, so a person can point at another helper or turn
the prompt off. Child launchers (post-command buttons) inherit the value.

Every git process the dialogs start goes through `Git::command`: the progress dialog,
`Git::output` and `Git::run` (for example `ls-remote` in the Push and Pull dialogs). So all of
them get the prompt. The shell extensions do not run the launcher's start-up and are unchanged.
`koopagit-merge` runs no network command and is unchanged.

## Part 3: packaging

`koopagit-askpass` must sit next to `koopagit-proc`, so every place that builds, copies, installs
or removes `koopagit-merge` also handles `koopagit-askpass`:

- `install.sh`: `CRATES`, the "Install to" plan row and the uninstall listing.
- `install.ps1`: `$Binaries` (`koopagit-askpass.exe`) and `$Crates`.
- `integrations/macos/build.sh`: the `cargo build -p` list, the copy loop and the `codesign`
  line.
- `integrations/macos/README.md`: the list of files in `KoopaGit.app/Contents/MacOS`.
- `integrations/nautilus/README.md` and the comment in `integrations/nautilus/install.sh`.
- `README.md`: the `cargo install`, `cargo uninstall`, `cargo build` and `Copy-Item` lines.

When the helper is missing (an older install, or a test binary), `helper_path` returns `None`
and git behaves as it does today.

## Divergences

Add to "Remote operations" in `docs/divergences.md`:

- **Askpass helper**: `koopagit-askpass`, not `SshAskPass.exe`. KoopaGit does not set
  `DISPLAY=:9999`. On Linux that would break programs git starts that need the real display,
  such as a graphical `pinentry` for signing. OpenSSH 8.4 and newer use the helper through
  `SSH_ASKPASS_REQUIRE=force` without `DISPLAY`. An older ssh behaves as before this change.
- The text box has no 255-character limit, so long access tokens fit.
- Cancel writes nothing to stdout and exits 1, where SshAskPass writes a newline and exits -1.
  Git and ssh treat both as a cancel.
- The Yes / No questions use KoopaGit's message box, not a Windows task dialog.

## How the build checks it

Tests in `koopagit-dialogs` (`askpass.rs`):

- **`classify_matches_sshaskpass`.** `Username for 'https://example.com': ` is
  `Text { masked: false }`. `Password for 'https://u@example.com': `,
  `Enter passphrase for key '/home/u/.ssh/id_ed25519': ` and `u@host's password: ` are
  `Text { masked: true }`. The ssh host key prompt ending in
  `Are you sure you want to continue connecting (yes/no/[fingerprint])? ` is `HostKey`.
  `Unlink of file 'a' failed. Should I try again? (y/n) ` is `Retry`. An empty prompt is
  `Text { masked: true }`. Upper-case variants (`PASSWORD`, `(YES/NO`) classify the same.
- **`output_matches_the_table`.** Each row of the table in Part 1.
- **`helper_path_is_none_without_the_binary`.** In a test binary (under `target/*/deps`) no
  `koopagit-askpass` sits next to it, so `helper_path()` is `None`.

Tests in `koopagit-core` (`git_cli.rs`):

- **`askpass_sets_the_prompt_variables`.** `Git::new(dir).with_askpass(Some(p)).command(["fetch"])`
  has `GIT_ASKPASS`, `SSH_ASKPASS` and `GIT_ASK_YESNO` equal to `p`, `SSH_ASKPASS_REQUIRE` equal
  to `force`, and still `GIT_TERMINAL_PROMPT=0` (read with `Command::get_envs`).
- **`no_askpass_leaves_the_command_as_before`.** With `with_askpass(None)`, none of the four
  variables is set on the command.
- **`git_reads_credentials_from_the_askpass_program`** (`cfg(unix)`, runs the real git). A shell
  script in a temp dir prints `user` when its argument contains `Username` and `s3cret`
  otherwise. Run `git credential fill` through `Git::command` with that script as askpass, a
  piped stdin holding `protocol=https\nhost=example.com\n\n`, and
  `-c credential.helper=` so no helper of the machine answers. The output holds
  `username=user` and `password=s3cret`, and stderr does not hold `s3cret`.
- **`cancelled_askpass_fails_with_gits_error`** (`cfg(unix)`). The same with a script that exits
  1. Git exits non-zero, and stderr holds `could not read Username`.

The build also opens the text box once on its machine, with
`KOOPAGIT_SNAPSHOT=<file.png> koopagit-askpass "Password for 'https://u@example.com': "`, and
looks at the picture: the prompt, a masked field and the two buttons.

`cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and
`cargo test --workspace --locked` pass.

## To-dos

None.

## Decisions

### Decision 1: What form does the askpass helper take?

- **A separate binary, `koopagit-askpass`, in its own crate.** Like TortoiseGit's
  `SshAskPass.exe`. Git and ssh run the askpass program with the prompt as its only argument, so
  a separate program needs no special mode. It is one more file to package.
- **A second binary inside the `koopagit-proc` crate.** The same program, but
  `cargo install --path crates/koopagit-proc` installs it without a packaging change on Linux.
  It goes against the workspace rule that each binary is its own crate.
- **A mode of `koopagit-proc`.** Git passes only the prompt, so `koopagit-proc` would have to
  detect the mode from an extra environment variable that every program git starts also
  inherits. A prompt such as `Username for ...` would otherwise be read as a command.

**Recommended:** a separate binary in its own crate.
**Chosen:** a separate binary in its own crate.
**Why:** it matches TortoiseGit, it needs no fragile mode detection, and it follows the
workspace rule that GUI, launcher and extensions are separate crates.

### Decision 2: Which environment variables does KoopaGit set?

- **`GIT_ASKPASS`, `SSH_ASKPASS`, `GIT_ASK_YESNO` and `SSH_ASKPASS_REQUIRE=force`, but not
  `DISPLAY`.** OpenSSH 8.4 and newer (Ubuntu 22.04, Debian 12, macOS and Git for Windows all ship
  newer) use the helper without `DISPLAY`.
- **All five, as TortoiseGit does, including `DISPLAY=:9999`.** Also covers OpenSSH older than
  8.4. On Linux a fake `DISPLAY` breaks graphical programs git starts, such as `pinentry-gtk` for
  commit signing.

**Recommended:** the four, without `DISPLAY`.
**Chosen:** the four, without `DISPLAY`.
**Why:** a fake display breaks real programs on Linux, and every supported platform ships an
OpenSSH that honours `SSH_ASKPASS_REQUIRE`. The divergence is recorded.

### Decision 3: How does git learn the helper's path?

- **The launcher sets `KOOPAGIT_ASKPASS` at start-up, and `Git::new` reads it.** The same pattern
  as `KOOPAGIT_GIT`. Only processes that opt in get the prompt, and a person can override or
  turn it off.
- **`Git::command` looks for `koopagit-askpass` next to `current_exe()` in every process.** No
  start-up step, but the core library would guess at the program layout, and in a shell
  extension `current_exe()` is the file manager.

**Recommended:** the launcher sets `KOOPAGIT_ASKPASS`.
**Chosen:** the launcher sets `KOOPAGIT_ASKPASS`.
**Why:** it keeps the core free of guesses about where programs live, and the test can set the
path directly with `with_askpass`.

### Decision 4: What if the user already set `GIT_ASKPASS`, `SSH_ASKPASS` or `core.askPass`?

- **KoopaGit's helper replaces them, as TortoiseGit does.** Every prompt looks the same, and a
  desktop's own askpass (for example `ksshaskpass`) is not used inside KoopaGit. A person can set
  `KOOPAGIT_ASKPASS` to their own program instead.
- **Keep the user's values and only fill in what is missing.** Respects existing setups, but the
  prompt then depends on the desktop, and `core.askPass` cannot be seen from the environment
  without reading git's config on every command.

**Recommended:** replace them.
**Chosen:** replace them.
**Why:** TortoiseGit does the same, and `KOOPAGIT_ASKPASS` gives a way to use another program.

### Decision 5: How does the helper decide what to show?

- **TortoiseGit's text tests:** `(yes/no` is a host key question, `Should I try again?` is a
  retry question, and otherwise a text box that is masked when the prompt holds `pass`.
- **ssh's hints**, such as `SSH_ASKPASS_PROMPT=confirm`. Git sends no hints, so the text tests
  would still be needed for git, and ssh sends no hint for the host key question.

**Recommended:** TortoiseGit's text tests.
**Chosen:** TortoiseGit's text tests.
**Why:** they cover git and ssh alike, and they give the same prompts as TortoiseGit.

### Decision 6: Does the text box limit the length of the answer?

- **No limit.** Long access tokens (some are longer than 255 characters) fit.
- **255 characters, as TortoiseGit.** A longer token is cut off without a warning, and the
  operation fails with an authentication error.

**Recommended:** no limit.
**Chosen:** no limit.
**Why:** the limit only causes silent failures. The divergence is recorded.

### Decision 7: How is it tested?

- **Pure functions (`classify`, `output`) with unit tests, `Command::get_envs` for the
  variables, and a real `git credential fill` with a script as askpass.** No window and no
  network are needed, and the git test shows the wiring works end to end, cancel included.
- **A test that drives the real `koopagit-askpass` window.** It needs a display and someone to
  answer, which CI does not have.

**Recommended:** pure functions, the variables, and `git credential fill`.
**Chosen:** pure functions, the variables, and `git credential fill`.
**Why:** each part of the flow is checked without a display. The build looks at the window once
with `KOOPAGIT_SNAPSHOT`.
