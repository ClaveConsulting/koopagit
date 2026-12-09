# Send Mail: Format Patch hand-off, Combine One Mail, patch preview, From and authentication

Issue: #97

## Goal

Sending patches by mail works end to end, as `docs/spec/spec-dialogs-3.md` §2 and §5 and
`docs/spec/spec-dialogs-2.md` §3 and §7 describe:

1. Format Patch with "Send Mail after create" opens Send Patch with the patch files that run
   created. Today it passes the output directory, Send Patch keeps only files, and the list is
   empty.
2. "Combine One Mail" over SMTP sends one mail holding all selected patches, inline or attached
   as upstream does. Today it adds `--compose --subject=` to `git send-email`, which opens an
   editor and still sends one mail per patch.
3. "Patch As Attachment" over SMTP sends each patch as a real MIME attachment. Today it adds
   `--attach`, which is a `git format-patch` option: `git send-email` treats it as a revision
   argument and the send fails.
4. Double-clicking a patch in the Send Patch list shows that patch file in KoopaGitUDiff. Today
   it runs `/command:diff /path:<patch> /unified`, which shows `git diff HEAD -- <patch>`.
5. The Email settings page has the "From" field and the "Credentials" group with "Login:", as
   upstream's `IDD_SETTINGSMTP` has. The sender, the login and "SMTP Server requires
   authentication" reach `git send-email` (`--from`, `--smtp-user`). The password is asked through
   `koopagit-askpass` and is never written to `settings.ini`.
6. "To:" and "CC:" are combo boxes with the address history, like the other history combos.
7. Request Pull with "Send Mail after create" sends the request text as the mail body, under the
   subject the user types in Send Patch, as upstream does. It is no longer sent as a patch.
8. Request Pull shows "Creating pull-request... Please wait..." while `git request-pull` runs,
   and Cancel stops it.
9. KoopaGitUDiff shows the line classes its settings page names: "Diff command", "Diff position",
   "Diff header", "Diff comment", "Diff added lines" and "Diff removed lines".

Every rule that turns the dialog's choices into mails and `git send-email` arguments is a pure
function with unit tests for each delivery mode.

Out of scope, and kept as documented divergences: SMTP goes through `git send-email`, MAPI stays a
`mailto:` link, "SMTP direct" does no MX lookup, the configured UDiff colours are not applied, and
"Store credentials..." / "Clear" are not offered.

## What TortoiseGit does

Read from `src/TortoiseProc/` on TortoiseGit `master`: `Commands/FormatPatchCommand.cpp`,
`AppUtils.cpp` (`SendPatchMail`, `RequestPull`), `SendMailDlg.cpp`, `SendMail.cpp`,
`SendMailPatch.cpp`, `Settings/SettingSMTP.cpp` and `src/Resources/TortoiseProcENG.rc`.

- **Format Patch hand-off.** After the progress dialog succeeds, `FormatPatchCommand` calls
  `CAppUtils::SendPatchMail(hWnd, cmd, progress.m_LogText)`. That overload walks the captured
  output line by line, skips empty lines and the line starting with "Success", and adds each
  remaining line as a patch path. `git format-patch` prints one created file per line.
- **Mails.** `CSendMailCombineable::Send` sends one combined mail, or one mail per file and stops
  at the first failure. Two classes build the mails:
  - `CSendMailPatch` (Send Patch from Format Patch, Apply Patches and the shell): a single mail
    takes its subject from the patch's `Subject:` header. Inline, the body is the patch body.
    Attached, the body is empty and the file is attached. A combined mail takes the typed subject.
    Inline, the bodies are concatenated with no separator. Attached, the body lists each patch's
    subject on its own line and every file is attached to the one mail.
  - `CSendMailCombineable` (Request Pull): every mail takes the typed subject. A single inline
    mail has the file's text as its body. A single attached mail has an empty body and the file
    attached. A combined inline mail has, per file, `<file name>:`, a newline, the text and a
    newline. A combined attached mail has an empty body and every file attached.
- **Request Pull.** It runs `git request-pull` into a temporary `pullrequest.txt` behind a
  modeless wait window: title "TortoiseGit", lines "Creating pull-request..." and "Please wait...",
  no progress bar. Cancel shows "User cancelled" and deletes the file. Failure shows "Failed to
  create pull-request." and git's error. With "Send Mail after create" it opens the Send Patch
  dialog in the same process with that one file and `m_bCustomSubject = true`, and sends with
  `CSendMailCombineable`. `m_bCustomSubject` keeps "Subject:" enabled whatever "Combine One Mail"
  says, and the subject is not filled from the file.
- **Send Patch.** To and CC are history combos on `TortoiseProc\EmailAddress\email*`, at most
  65535 entries. On Send, each `;`-separated address of To and CC is added.
- **Email page** (`IDD_SETTINGSMTP`), in order: "Delivery:", "SMTP Server:", "Port:", "From"
  (an edit box, disabled in the template, bound to no setting), "Encryption", "SMTP Server
  requires authentication", group "Credentials" with "Login:" (read only), "&Store
  credentials..." and "&Clear". The login and password live in the Windows credential store
  under `TortoiseGit:SMTP-Credentials`. The sender of every mail is git's `user.name` and
  `user.email`.

## Part 1: pure mail rules in `crates/koopagit-core/src/misccmds.rs`

### The mails

```rust
pub enum MailKind { Patch, Text }      // CSendMailPatch, CSendMailCombineable
pub struct MailOptions { pub subject: String, pub attachment: bool, pub combine: bool, pub kind: MailKind }
pub struct MailSource { pub path: PathBuf, pub text: String }
pub struct Mail { pub subject: String, pub body: String, pub attachments: Vec<PathBuf> }

pub fn plan_mails(sources: &[MailSource], opts: &MailOptions) -> Vec<Mail>;
```

`plan_mails` returns the mails in source order, following upstream exactly. For a patch, the
subject and body come from `parse_patch`. "File name" is the last path component.

| Kind | Combine | Attachment | Mails |
|---|---|---|---|
| Patch | off | off | One per file. Subject: the patch's subject. Body: the patch body. |
| Patch | off | on | One per file. Subject: the patch's subject. Body: empty. The file is attached. |
| Patch | on | off | One. Subject: typed. Body: every patch body, concatenated with no separator. |
| Patch | on | on | One. Subject: typed. Body: each patch's subject followed by `\n`. Every file is attached. |
| Text | off | off | One per file. Subject: typed. Body: the file's text. |
| Text | off | on | One per file. Subject: typed. Body: empty. The file is attached. |
| Text | on | off | One. Subject: typed. Body: per file `<file name>:\n<text>\n`. |
| Text | on | on | One. Subject: typed. Body: empty. Every file is attached. |

`pub fn send_as_is(opts: &MailOptions) -> bool` is true for Patch with Combine and Attachment
both off. Over SMTP those mails are the patch files themselves, handed to `git send-email`
unchanged, so git keeps the patch's author, date and threading headers.

### The message files

```rust
pub fn render_message(mail: &Mail, attachments: &[MailSource], boundary: &str) -> String;
```

Every other SMTP mail is written as one RFC 822 message file, and `git send-email` sends each file
as one mail. Lines end in `\n`. `attachments` holds the text of `mail.attachments`, in the same
order.

- Headers: `Subject:`, `MIME-Version: 1.0`, then the content headers below. There is no `From:`,
  `To:` or `Date:` header: `git send-email` adds them from its arguments.
- A subject with only ASCII characters is written as it is. Any other subject is written as RFC
  2047 encoded words, `=?UTF-8?B?<base64>?=`, each at most 75 characters, split only between
  characters, joined by `\n ` (a folded header line).
- Without attachments: `Content-Type: text/plain; charset=UTF-8` and
  `Content-Transfer-Encoding: 8bit`, an empty line, then the body.
- With attachments: `Content-Type: multipart/mixed; boundary="<boundary>"`, an empty line, then:
  - `--<boundary>`, a text part with `Content-Type: text/plain; charset=UTF-8`,
    `Content-Transfer-Encoding: 8bit`, an empty line and the body;
  - per attachment, `--<boundary>`, then `Content-Type: text/x-patch; charset=UTF-8;
    name="<file name>"`, `Content-Disposition: attachment; filename="<file name>"`,
    `Content-Transfer-Encoding: base64`, an empty line, and the file's bytes in base64, 76
    characters per line;
  - `--<boundary>--`.
- A `"` or `\` in a file name is escaped with `\` inside the quoted parameter.

Base64 comes from the `base64` crate (0.23.1, already in `Cargo.lock`), added as a dependency of
`koopagit-core`. The caller picks the boundary: `koopagit-` followed by the current time in
nanoseconds as hex. It cannot occur in base64 text, and a body that holds it by chance is not a
case this spec handles.

### The `git send-email` arguments

```rust
pub enum SmtpEncryption { None, StartTls, Ssl }
pub struct SmtpServer { pub host: String, pub port: u32, pub encryption: SmtpEncryption }
pub struct SendEmail {
    pub to: Vec<String>, pub cc: Vec<String>,
    pub from: Option<String>, pub server: Option<SmtpServer>, pub user: Option<String>,
    pub files: Vec<PathBuf>,
}
pub fn send_email_args(req: &SendEmail) -> Vec<String>;
```

The order is fixed:
`send-email --confirm=never --suppress-cc=all [--from=<from>] [--smtp-server=<host>
--smtp-server-port=<port> [--smtp-encryption=tls|ssl]] [--smtp-user=<user>] --to=<a>...
--cc=<a>... <files>`.

- `--suppress-cc=all`: the mail goes only to the typed To and CC, as upstream's does. Git would
  otherwise add the patch author and the `Signed-off-by:` people.
- Empty or blank addresses are dropped, and addresses are trimmed, as today.
- Files keep today's rule: no `--`, and a name starting with `-` gets a `./` prefix.
- `--compose`, `--subject=` and `--attach` are gone.

The old `send_email_args(to, cc, subject, patches)` is replaced, and `sendmail.rs`'s
`smtp_args` moves into the rules below.

### Settings to arguments: `crates/koopagit-dialogs/src/sendmail.rs`

```rust
fn smtp_options(s: &Settings) -> (Option<SmtpServer>, Option<String>);
```

- The server is set when `TortoiseProc\SendMail\Address` is not empty, as today (port
  `TortoiseProc\SendMail\Port`, default 25; encryption `TortoiseProc\SendMail\Encryption`, 1 =
  STARTTLS gives `tls`, 2 = SSL gives `ssl`).
- The user is set when `TortoiseProc\SendMail\AuthenticationRequired` is 1 and
  `TortoiseProc\SendMail\Login` is not empty after trimming.
- From: `<user.name> <<user.email>>` read from the repository's git config. When either is empty,
  there is no `--from`, and `git send-email` falls back to git's identity on its own.

### Format Patch output to files

```rust
pub fn format_patch_files(output: &str, workdir: &Path) -> Vec<PathBuf>;
```

Each line of the progress output, trimmed, that ends in `.patch` is a created file. A relative
line is joined to `workdir`. The command line the progress window echoes ends in `--`, and the
"Success (... ms @ ...)" line does not end in `.patch`, so neither is taken. The caller then keeps
only paths that are existing files.

## Part 2: Format Patch opens Send Patch with the created files

- `crates/koopagit-dialogs/src/progress.rs` gets
  `pub fn run_with_output(job: ProgressJob) -> Result<(bool, String), slint::PlatformError>`.
  It returns the output buffer's text after git exits. `run` calls it and drops the text.
- `crates/koopagit-dialogs/src/export.rs` runs Format Patch with `run_with_output`. On success
  with "Send Mail after create" checked, it takes `format_patch_files(&output, workdir)`, keeps
  the existing files, and writes them to a path file (`koopagit_core::tempfiles::new_file`). It
  then launches `sendmail /pathfile:<file> /deletepathfile`. An empty list still opens Send
  Patch, as upstream's empty list does.
- The path file uses the format `decode_pathfile` reads: UTF-8 lines on Windows, NUL-terminated
  raw bytes on Linux and macOS. A new `pub fn encode_pathfile(paths: &[PathBuf]) -> Vec<u8>` in
  `crates/koopagit-core/src/launcher.rs` writes it, with a round-trip test against
  `decode_pathfile`.

## Part 3: the Send Patch dialog

### One entry point for both kinds

`sendmail::run(ctx)` (`/command:sendmail`) calls a new
`sendmail::send(ctx, files, MailKind::Patch)` with the files among `ctx.paths`. Request Pull calls
`sendmail::send(ctx, vec![pullrequest_txt], MailKind::Text)` in its own process.
`send` returns 0 when the mails went out, and 1 on Cancel or a failure.

With `MailKind::Text`, the dialog's new `custom-subject` property is true: "Subject:" is enabled
whatever "Combine One Mail" says, and it starts empty. With `MailKind::Patch`, behaviour stays as
today: "Subject:" follows "Combine One Mail", and a single patch fills it from its `Subject:`.

### Sending

On Send, the dialog reads each checked file into a `MailSource` and calls `plan_mails`.

- **`mailto:` route** (delivery MAPI, or no `git send-email`): one `mailto:` link per mail, as
  today. The body is the mail's body followed by one line `(attach: <path>)` per attachment.
- **SMTP route:** when `send_as_is`, the files are the checked patch files. Otherwise each mail is
  rendered with `render_message` into a new temp file (`tempfiles::new_file("mail", ".eml")`), in
  mail order. Then one `git send-email` runs in the progress window (`run_job`, title "Send
  Patch") with `send_email_args`. The Send Patch process outlives the command, so its temp
  session keeps the files until git is done.
- **Password.** `--smtp-user` makes `git send-email` ask `git credential fill` for the password.
  Git asks through `GIT_ASKPASS`, which the launcher already points at `koopagit-askpass` (#46).
  A credential helper the user configured may answer or store it: that is git's behaviour.
  KoopaGit stores nothing.

### Patch preview

Double-clicking a row opens the file in KoopaGitUDiff the way Apply Patches does:
`koopagit-merge /diff:<file>` through `diffcmd::sibling_exe`. The `/command:diff` launch goes.

### To and CC history

"To:" and "CC:" become `EditCombo`s. Both list the `TortoiseProc\EmailAddress` / `email`
history, most recent first. Picking an entry replaces the field's text. "To:" still starts with
the most recent address, as today. Saving stays as today: each address of To and CC is pushed,
at most 65535 entries.

## Part 4: the Email settings page

`email()` in `crates/koopagit-dialogs/src/settings/pages.rs` follows `IDD_SETTINGSMTP`'s order:

1. "Delivery:" (unchanged)
2. "SMTP Server:" (unchanged)
3. "Port:" (unchanged)
4. "From": a disabled text field. It shows `<user.name> <<user.email>>` from the git config of the
   settings dialog's repository (the global config without one), or stays empty when either is
   unset. It stores nothing.
5. "Encryption" (unchanged)
6. "SMTP Server requires authentication" (unchanged)
7. Group "Credentials": "Login:", a text field stored as `TortoiseProc\SendMail\Login`, default
   empty.
8. A note: "The password is asked when a mail is sent. KoopaGit does not store it; a git
   credential helper may."

The old note about `sendemail.smtpUser` and `sendemail.smtpPass` goes.

## Part 5: Request Pull

`crates/koopagit-dialogs/src/subadd.rs`, `request_pull`:

- **Wait.** After OK passes the empty-end check, the dialog stays open. A new `busy` property
  disables Start, Repository URL, End, "Send Mail after create" and OK. The notice reads
  "Creating pull-request... Please wait...". `git request-pull` runs on a worker thread with
  today's arguments. Its stdout goes to `pullrequest.txt` as today.
- **Cancel** (button, Escape or closing the window) while git runs stops git the way the progress
  window's Abort does. It then deletes the file, hides the dialog and shows the message
  "User cancelled" (caption "KoopaGit"). The command returns 1.
- **Done.** Success hides the dialog and goes on. Failure hides it and shows today's "Failed to
  create pull-request." with git's error.
- **Send Mail.** With "Send Mail after create", `sendmail::send(ctx, vec![file], MailKind::Text)`
  runs in this process. Without it, the file opens in the editor, as today. The
  `spawn_launcher(sendmail ...)` call goes.

## Part 6: KoopaGitUDiff line classes

`udiff_kind` in `crates/koopagit-dialogs/src/viewers.rs` follows the diff lexer TortoiseGitUDiff
uses. The first rule that matches wins:

| Rule | Class | `kind` |
|---|---|---|
| starts with `diff ` or `Index: ` | Diff command | 5 |
| starts with `--- `, `+++ ` or `====` | Diff header | 4 |
| is exactly `---`, or starts with `@@` | Diff position | 3 |
| starts with `-` | Diff removed lines | 2 |
| starts with `+` | Diff added lines | 1 |
| is empty or starts with a space | default | 0 |
| anything else (`index ...`, `new file mode ...`, `rename ...`, `\ No newline ...`, mail headers, an unindented commit message) | Diff comment | 6 |

The counts in the status line still count kinds 1 and 2 only.

`crates/koopagit-ui/ui/viewers.slint` draws them with theme colours, not the configured ones
(see "Divergences"):

- default, added, removed and position: as today;
- header: bold, as today's kind 4;
- command: bold, with the row background `Theme.diff-header`;
- comment: a new `Theme.diff-comment-fg` text colour: `#008000` in Classic and the light look,
  `#6a9955` in the dark look.

## Divergences

`docs/divergences.md` changes these rows:

- **Send Mail delivery:** add that "Patch As Attachment" and "Combine One Mail" mails are built
  by KoopaGit as MIME message files and sent with `git send-email`, with `--suppress-cc=all`.
- **Email settings credentials:** "Login:" is an editable field stored as
  `TortoiseProc\SendMail\Login`, because there is no credential store to read it from. The
  password is asked through `koopagit-askpass` on each send, or answered by a git credential
  helper. "Store credentials..." and "Clear" stay out.
- **Email settings From (new row):** upstream's "From" is a disabled, empty field bound to
  nothing. KoopaGit's is disabled too, but shows the identity the mail is sent from.
- **Request Pull wait (new row):** upstream shows a separate wait window. KoopaGit shows the
  text in the Request Pull dialog, which stays open while git runs. Reason: the dialog shows the
  same text and Cancel, without a second window.
- **Conflict, UDiff and Blame viewers: colours and fonts:** add that KoopaGitUDiff tells the
  settings page's six line classes apart with theme colours.

## How the build checks it

Each finding is reproduced by a test before the fix:

- `plan_mails`: all eight rows of the table, with two sources, checking subject, body and
  attachments.
- `send_as_is`: true only for Patch, inline, single.
- `render_message`: an inline mail, a mail with two attachments (checked header by header, and the
  base64 lines decoded back to the file), a non-ASCII subject longer than one encoded word, and a
  file name with `"`.
- `send_email_args`: plain; with server and STARTTLS; with SSL; with `--from` and `--smtp-user`;
  CC only; a file starting with `-`. One test asserts that `--compose`, `--subject` and `--attach`
  never appear.
- `smtp_options`: no server; server with each encryption; authentication off with a login (no
  user); authentication on with an empty login (no user); authentication on with a login.
- `format_patch_files`: a real progress transcript (echoed command line, two relative paths, the
  "Success" line), and an absolute `-o` directory.
- `encode_pathfile` and `decode_pathfile` round-trip names with spaces and non-ASCII characters.
- A core test with a fixture repository runs `git format-patch` through the same arguments and
  checks that `format_patch_files` of its stdout names exactly the created files.
- `udiff_kind`: one line per rule of the table, including `---`, `index abc..def`, `Index: x`
  and an empty line.
- The Email page lists "From" and "Login:" in upstream's order (a test on `email()`).

The workspace's `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test`
pass.

## To-dos

None.

## Decisions

### Decision 1: How does Format Patch learn which files it created?

- **Parse the progress output.** `git format-patch` prints each file it writes, and upstream reads
  them from the captured log.
- **Compare the directory before and after.** Files that are new or whose modification time
  changed.
- **Pass the directory and let Send Patch list every `*.patch` in it.**

**Recommended:** parse the progress output.
**Chosen:** parse the progress output.
**Why:** it is upstream's method and names exactly this run's files. Listing the directory would
also send patches left from an earlier run. Comparing times depends on file system time
resolution.

### Decision 2: How does the file list reach Send Patch?

- **A path file (`/pathfile:<file> /deletepathfile`).**
- **`/path:<a>*<b>*...` on the command line.**

**Recommended:** a path file.
**Chosen:** a path file.
**Why:** a long series of patches can exceed the Windows command-line limit. The launcher already
reads path files and deletes them with `/deletepathfile`.

### Decision 3: How are combined and attached mails sent over SMTP?

- **KoopaGit writes each mail as a MIME message file and `git send-email` sends the files.**
- **Keep `--compose`.** It opens an editor and sends one mail per patch, which is the bug.
- **A Rust SMTP client in KoopaGit.** It sends what upstream sends, but it replaces the settled
  `git send-email` route and needs TLS, authentication and credential handling of its own.

**Recommended:** message files sent by `git send-email`.
**Chosen:** message files sent by `git send-email`.
**Why:** `git send-email` sends any RFC 822 file as one mail and keeps its MIME headers. The
documented SMTP route, the server settings and the askpass prompt all stay as they are.

### Decision 4: How are attachments encoded?

- **Base64.**
- **8bit text.**

**Recommended:** base64.
**Chosen:** base64.
**Why:** with 8bit, a patch line over 998 characters makes `git send-email` re-encode the whole
message as quoted-printable, which breaks the MIME part headers. Base64 lines are short ASCII, so
git never re-encodes them.

### Decision 5: Where does the SMTP login live?

- **A settings key, `TortoiseProc\SendMail\Login`.**
- **Git config `sendemail.smtpUser`.**

**Recommended:** the settings key.
**Chosen:** the settings key.
**Why:** all Email page values stay in one place. "SMTP Server requires authentication" can then
decide whether the login is sent. With the git config key, `git send-email` would authenticate
whatever the checkbox says. A login is not a secret. The password is never stored.

### Decision 6: What is the sender, and what does the "From" field do?

- **Git's `user.name` and `user.email`, shown in a disabled "From" field.**
- **An editable "From" field with its own settings key.**

**Recommended:** git's identity, shown in a disabled field.
**Chosen:** git's identity, shown in a disabled field.
**Why:** upstream sends from git's identity, and its "From" edit box is disabled and bound to
nothing. Showing the identity there tells the user what the mail will say, without a setting
upstream does not have.

### Decision 7: How does Request Pull send its mail?

- **It calls Send Patch in its own process, in text mode.**
- **It launches `/command:sendmail` with a new switch for text mode.**

**Recommended:** in its own process.
**Chosen:** in its own process.
**Why:** upstream opens the dialog in the same process, and TortoiseGitProc has no such switch.
The temporary file also lives until the mail is sent.

### Decision 8: Where does Request Pull show that git is running?

- **In the Request Pull dialog, which stays open with its controls disabled.**
- **In the progress window.** It would print the whole request text as output, and it would mix
  stderr into the text that becomes the mail.
- **A separate small wait window, like upstream's.**

**Recommended:** in the Request Pull dialog.
**Chosen:** in the Request Pull dialog.
**Why:** it shows the same text and offers Cancel, without a new window type. The difference is
recorded in `docs/divergences.md`.

### Decision 9: Which colours does KoopaGitUDiff use for the new classes?

- **Theme colours.**
- **The `UDiffFore*Color` / `UDiffBack*Color` settings.**

**Recommended:** theme colours.
**Chosen:** theme colours.
**Why:** `docs/divergences.md` already records that the viewers use theme colours, so they
follow the light, dark and Classic looks. Applying the configured colours is a separate change to
shared view code.

### Decision 10: Does `git send-email` add recipients of its own?

- **No: `--suppress-cc=all`.**
- **Yes: git's default adds the patch author and `Signed-off-by:` people as CC.**

**Recommended:** `--suppress-cc=all`.
**Chosen:** `--suppress-cc=all`.
**Why:** upstream sends only to the To and CC the user typed. A mail to people the user did not
name cannot be taken back.
