# Send Mail: Format Patch hand-off, Combine One Mail, patch preview, From and authentication

**Goal:** sending patches and pull requests by mail works end to end, with every mail and
`git send-email` rule as a tested pure function.

**Spec:** `docs/superpowers/specs/2026-12-09-send-mail-format-patch-hand-off-sends-no-design.md`

## Drift

- The shell's own path file writer (`crates/koopagit-shell/src/pathfile.rs`) writes UTF-16LE on
  Windows. The spec asks for a new `encode_pathfile` in core that writes UTF-8 lines on Windows
  and NUL-terminated bytes elsewhere. Both are formats `decode_pathfile` reads. I build the spec's
  encoder and leave the shell's writer alone.
- `Runner::run` in `crates/koopagit-dialogs/src/gitrun.rs` sends stdout and stderr to one
  callback. Request Pull needs stdout alone for `pullrequest.txt` and stderr for the error
  message, so the runner gets a variant with one callback per stream. `run` calls it with the
  same callback twice.
- The launcher finds Send Patch's repository from its paths. Patches written outside the work
  tree would leave it without one, so Format Patch adds the work tree to the path file, as Apply
  Patches already does. Send Patch lists only files, so the folder is not shown.
- The sender (`<user.name> <<user.email>>`) is needed by both the Send Patch dialog and the
  Email page, so a small pure helper in `misccmds.rs` builds it from the two values.
- The settings page model has no display-only text bound to a computed value. A new store kind
  for the sender identity is added, filled once when the settings window opens.

## Global constraints

- Names shown to people: "KoopaGit", "KoopaGitUDiff", "Send Patch", "Combine One Mail",
  "Patch As Attachment", "From", "Credentials", "Login:", "SMTP Server requires authentication".
- Settings keys keep upstream names: `TortoiseProc\SendMail\Address`, `...\Port` (default 25),
  `...\Encryption` (1 STARTTLS gives `tls`, 2 SSL gives `ssl`), `...\AuthenticationRequired`,
  `...\Login` (default empty), address history `TortoiseProc\EmailAddress` / `email`, at most
  65535 entries.
- `git send-email` argument order is fixed (spec Part 1, "The `git send-email` arguments"):
  `--confirm=never --suppress-cc=all`, then from, server, user, to, cc, files. Never `--compose`,
  `--subject` or `--attach`.
- Message files: lines end in `\n`; no `From:`, `To:` or `Date:` header; non-ASCII subjects as
  RFC 2047 `=?UTF-8?B?...?=` words of at most 75 characters joined by `\n `; attachments base64,
  76 characters per line; boundary `koopagit-<nanoseconds in hex>`.
- The password is never written to `settings.ini`.
- Request Pull notice: "Creating pull-request... Please wait..."; cancel message "User cancelled"
  with caption "KoopaGit"; failure "Failed to create pull-request." with git's error.
- UDiff comment colour `#008000` in Classic and the light look, `#6a9955` in the dark look.
- Every change ends with `cargo fmt --check`, clippy with `-D warnings` and `cargo test` passing.

## File list

- `crates/koopagit-core/Cargo.toml`: adds `base64` 0.23.
- `crates/koopagit-core/src/misccmds.rs`: mail planning, message rendering, `git send-email`
  arguments, the sender helper and `format_patch_files`.
- `crates/koopagit-core/src/launcher.rs`: `encode_pathfile` beside `decode_pathfile`.
- `crates/koopagit-dialogs/src/sendmail.rs`: the Send Patch dialog, `send(ctx, files, kind)`,
  `smtp_options`, both delivery routes.
- `crates/koopagit-ui/ui/extras.slint`: Send Patch To/CC combos and `custom-subject`.
- `crates/koopagit-dialogs/src/progress.rs`: `run_with_output`.
- `crates/koopagit-dialogs/src/export.rs`: Format Patch hands the created files to Send Patch.
- `crates/koopagit-dialogs/src/settings/pages.rs` and `settings/mod.rs`: Email page "From",
  "Credentials" group and "Login:".
- `crates/koopagit-dialogs/src/gitrun.rs`: run with separate stdout and stderr callbacks.
- `crates/koopagit-dialogs/src/subadd.rs` and `crates/koopagit-ui/ui/subadd.slint`: Request Pull
  waits in its dialog, can be cancelled, and mails the text through `sendmail::send`.
- `crates/koopagit-dialogs/src/viewers.rs`, `crates/koopagit-ui/ui/viewers.slint`,
  `crates/koopagit-ui/ui/theme.slint`: UDiff line classes and the comment colour.
- `docs/divergences.md`: the rows the spec's "Divergences" section lists, each with its task.

## Tasks

### Task 1: mail rules and the Send Patch sending

Deliverable: Send Patch sends every delivery mode correctly over SMTP and `mailto:`, with From
and the SMTP login, using the pure rules.
Spec: Part 1 "The mails", "The message files", "The `git send-email` arguments", "Settings to
arguments"; Part 3 "Sending" and "Password"; Divergences "Send Mail delivery".
Files: core `Cargo.toml`, `misccmds.rs`; `sendmail.rs`; `docs/divergences.md`.
Produces: `MailKind { Patch, Text }`, `MailOptions`, `MailSource`, `Mail`,
`plan_mails(&[MailSource], &MailOptions) -> Vec<Mail>`, `send_as_is(&MailOptions) -> bool`,
`render_message(&Mail, &[MailSource], &str) -> String`, `SmtpEncryption`, `SmtpServer`,
`SendEmail`, `send_email_args(&SendEmail) -> Vec<String>`,
`sender(name, email) -> Option<String>` in `misccmds`; `smtp_options(&Settings)` in `sendmail.rs`.

### Task 2: the Send Patch dialog

Deliverable: one entry point `sendmail::send(ctx, files, kind)` with a text mode, patch preview
in KoopaGitUDiff, and To/CC history combos.
Spec: Part 3 "One entry point for both kinds", "Patch preview", "To and CC history".
Files: `sendmail.rs`, `extras.slint`.
Produces: `pub fn send(ctx: &mut Context, files: Vec<PathBuf>, kind: MailKind) -> DialogResult<i32>`,
0 when mails went out, 1 on Cancel or failure.

### Task 3: Format Patch hands its files to Send Patch

Deliverable: Format Patch with "Send Mail after create" opens Send Patch listing exactly the
files that run created.
Spec: Part 1 "Format Patch output to files"; Part 2.
Files: `misccmds.rs`, `launcher.rs`, `progress.rs`, `export.rs`.
Produces: `format_patch_files(&str, &Path) -> Vec<PathBuf>`,
`encode_pathfile(&[PathBuf]) -> Vec<u8>`, `progress::run_with_output(ProgressJob) ->
Result<(bool, String), PlatformError>`.

### Task 4: the Email settings page

Deliverable: the Email page shows "From" (the git identity, disabled) and a "Credentials" group
with "Login:", in `IDD_SETTINGSMTP` order, with the new password note.
Spec: Part 4; Divergences "Email settings credentials" and "Email settings From".
Files: `settings/pages.rs`, `settings/mod.rs`, `docs/divergences.md`.

### Task 5: Request Pull waits, cancels and mails its text

Deliverable: Request Pull keeps its dialog open with "Creating pull-request... Please wait..."
while git runs, Cancel stops git, and "Send Mail after create" sends the text as a mail body.
Spec: Part 5; Divergences "Request Pull wait".
Files: `gitrun.rs`, `subadd.rs`, `subadd.slint`, `docs/divergences.md`.
Produces: `Runner::run_split(cmd, on_stdout, on_stderr) -> RunResult`.

### Task 6: KoopaGitUDiff line classes

Deliverable: KoopaGitUDiff tells apart command, header, position, added, removed, comment and
default lines with theme colours.
Spec: Part 6; Divergences "Conflict, UDiff and Blame viewers: colours and fonts".
Files: `viewers.rs`, `viewers.slint`, `theme.slint`, `docs/divergences.md`.

## Spec coverage

Goal 1 → Task 3. Goals 2, 3 → Task 1. Goal 4 → Task 2. Goal 5 → Tasks 1 and 4. Goal 6 → Task 2.
Goals 7, 8 → Task 5 (it uses Task 2's `send`). Goal 9 → Task 6. "How the build checks it" is
split by the task that owns each function. There are no operator to-dos.
