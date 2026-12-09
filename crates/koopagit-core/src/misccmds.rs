//! Pure helpers for the less common commands: git-svn, Send Mail, proxy,
//! daemon and drag-and-drop operations.

use std::path::{Path, PathBuf};

use crate::git_cli::{chunk_args, unquote_path};
use crate::{Repo, Result};

fn s(v: &str) -> String {
    v.to_owned()
}

// ----- git-svn -------------------------------------------------------------

/// The SVN tracking ref from `svn-remote.svn.fetch` (`trunk:refs/remotes/trunk`
/// → `remotes/trunk`), as `SVNRebaseCommand` / `SVNFetchCommand` derive it.
pub fn svn_upstream(fetch_value: &str) -> Option<String> {
    let first = fetch_value.lines().next()?.trim();
    let after = &first[first.find(':')?..];
    let r = after
        .strip_prefix(":refs/")
        .unwrap_or(after.trim_start_matches(':'));
    (!r.is_empty()).then(|| r.to_owned())
}

/// `git svn dcommit [--rmdir]`.
pub fn svn_dcommit(rmdir: bool) -> Vec<String> {
    let mut a = vec![s("svn"), s("dcommit")];
    if rmdir {
        a.push(s("--rmdir"));
    }
    a
}

impl Repo {
    pub fn svn_upstream(&self) -> Option<String> {
        let v = self.git().run(["config", "svn-remote.svn.fetch"]).ok()?;
        svn_upstream(&v)
    }

    /// Whether the working tree has no changes to tracked files
    /// (`CGit::CheckCleanWorkTree`).
    pub fn is_clean(&self) -> bool {
        let git = self.git();
        git.output(["diff", "--quiet"]).is_ok_and(|o| o.success())
            && git
                .output(["diff", "--cached", "--quiet"])
                .is_ok_and(|o| o.success())
    }

    /// Branch and tag names containing `commit` (`GetRefsCommitIsOn`).
    pub fn refs_containing(&self, commit: &str) -> Result<Vec<String>> {
        let out = self.git().run([
            "for-each-ref",
            "--format=%(refname)",
            "--contains",
            commit,
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ])?;
        Ok(out
            .lines()
            .filter(|l| !l.ends_with("/HEAD"))
            .map(|l| {
                l.strip_prefix("refs/heads/")
                    .or_else(|| l.strip_prefix("refs/"))
                    .unwrap_or(l)
                    .to_owned()
            })
            .collect())
    }
}

// ----- Send Mail -----------------------------------------------------------

/// A patch file produced by `git format-patch` (`CSerialPatch::Parse`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailPatch {
    pub subject: String,
    pub body: String,
}

/// Reads the `Subject:` header (with RFC 2822 continuation lines) and the body.
pub fn parse_patch(text: &str) -> MailPatch {
    let mut subject = String::new();
    let mut in_subject = false;
    let mut body_start = text.len();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let l = line.trim_end_matches(['\r', '\n']);
        if in_subject && (l.starts_with(' ') || l.starts_with('\t')) {
            subject.push(' ');
            subject.push_str(l.trim());
        } else if let Some(rest) = l.strip_prefix("Subject: ") {
            subject = rest.trim().to_owned();
            in_subject = true;
        } else {
            in_subject = false;
            if l.is_empty() && !subject.is_empty() {
                body_start = offset + line.len();
                break;
            }
        }
        offset += line.len();
    }
    MailPatch {
        subject,
        body: text.get(body_start..).unwrap_or_default().to_owned(),
    }
}

fn percent_encode(v: &str) -> String {
    let mut out = String::new();
    for b in v.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'@' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// A `mailto:` URL for the default mail client (attachments are not possible
/// through `mailto:`).
pub fn mailto(to: &[String], cc: &[String], subject: &str, body: &str) -> String {
    let mut url = format!(
        "mailto:{}",
        to.iter()
            .map(|t| percent_encode(t.trim()))
            .collect::<Vec<_>>()
            .join(",")
    );
    let mut q = Vec::new();
    if !cc.is_empty() {
        q.push(format!(
            "cc={}",
            cc.iter()
                .map(|c| percent_encode(c.trim()))
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    q.push(format!("subject={}", percent_encode(subject)));
    q.push(format!("body={}", percent_encode(body)));
    url.push('?');
    url.push_str(&q.join("&"));
    url
}

/// Which upstream class builds the mails: `CSendMailPatch` (patch files) or
/// `CSendMailCombineable` (Request Pull's text file).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailKind {
    Patch,
    Text,
}

/// The Send Patch dialog's choices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailOptions {
    /// The typed "Subject:".
    pub subject: String,
    pub attachment: bool,
    pub combine: bool,
    pub kind: MailKind,
}

/// A checked file and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailSource {
    pub path: PathBuf,
    pub text: String,
}

/// One mail to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mail {
    pub subject: String,
    pub body: String,
    pub attachments: Vec<PathBuf>,
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string_lossy().into_owned())
}

/// The mails for `sources`, in source order (`CSendMailCombineable::Send`,
/// `CSendMailPatch` / `CSendMailCombineable` `SendAsSingleMail` and
/// `SendAsCombinedMail`).
pub fn plan_mails(sources: &[MailSource], opts: &MailOptions) -> Vec<Mail> {
    if sources.is_empty() {
        return Vec::new();
    }
    let patches: Vec<MailPatch> = sources.iter().map(|s| parse_patch(&s.text)).collect();
    let typed = || opts.subject.clone();
    if opts.combine {
        let body: String = match (opts.kind, opts.attachment) {
            (MailKind::Patch, false) => patches.iter().map(|p| p.body.as_str()).collect(),
            (MailKind::Patch, true) => patches.iter().map(|p| format!("{}\n", p.subject)).collect(),
            (MailKind::Text, false) => sources
                .iter()
                .map(|s| format!("{}:\n{}\n", file_name(&s.path), s.text))
                .collect(),
            (MailKind::Text, true) => String::new(),
        };
        let attachments = if opts.attachment {
            sources.iter().map(|s| s.path.clone()).collect()
        } else {
            Vec::new()
        };
        return vec![Mail {
            subject: typed(),
            body,
            attachments,
        }];
    }
    sources
        .iter()
        .zip(patches)
        .map(|(s, p)| {
            let subject = match opts.kind {
                MailKind::Patch => p.subject,
                MailKind::Text => typed(),
            };
            let (body, attachments) = match (opts.kind, opts.attachment) {
                (_, true) => (String::new(), vec![s.path.clone()]),
                (MailKind::Patch, false) => (p.body, Vec::new()),
                (MailKind::Text, false) => (s.text.clone(), Vec::new()),
            };
            Mail {
                subject,
                body,
                attachments,
            }
        })
        .collect()
}

/// Single inline patches go to `git send-email` as the patch files themselves,
/// which keeps their author, date and threading headers.
pub fn send_as_is(opts: &MailOptions) -> bool {
    opts.kind == MailKind::Patch && !opts.combine && !opts.attachment
}

fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// A subject header value: as it is when ASCII, otherwise RFC 2047 encoded
/// words of at most 75 characters, split between characters, folded with `\n `.
fn encode_subject(subject: &str) -> String {
    if subject.is_ascii() {
        return subject.to_owned();
    }
    // `=?UTF-8?B?` and `?=` take 12 characters; 60 base64 characters hold 45 bytes.
    const MAX_BYTES: usize = 45;
    let mut words = Vec::new();
    let mut chunk = String::new();
    for c in subject.chars() {
        if chunk.len() + c.len_utf8() > MAX_BYTES {
            words.push(format!("=?UTF-8?B?{}?=", b64(chunk.as_bytes())));
            chunk.clear();
        }
        chunk.push(c);
    }
    if !chunk.is_empty() {
        words.push(format!("=?UTF-8?B?{}?=", b64(chunk.as_bytes())));
    }
    words.join("\n ")
}

fn quote_param(v: &str) -> String {
    v.replace('\\', "\\\\").replace('"', "\\\"")
}

/// One RFC 822 message file for `git send-email`. `attachments` holds the
/// text of `mail.attachments`, in the same order. There is no `From:`, `To:`
/// or `Date:`: `git send-email` adds them.
pub fn render_message(mail: &Mail, attachments: &[MailSource], boundary: &str) -> String {
    const TEXT: &str = "Content-Type: text/plain; charset=UTF-8\nContent-Transfer-Encoding: 8bit\n";
    let mut m = format!(
        "Subject: {}\nMIME-Version: 1.0\n",
        encode_subject(&mail.subject)
    );
    if mail.attachments.is_empty() {
        m.push_str(TEXT);
        m.push('\n');
        m.push_str(&mail.body);
        return m;
    }
    m.push_str(&format!(
        "Content-Type: multipart/mixed; boundary=\"{boundary}\"\n\n--{boundary}\n{TEXT}\n"
    ));
    m.push_str(&mail.body);
    if !mail.body.is_empty() && !mail.body.ends_with('\n') {
        m.push('\n');
    }
    for a in attachments {
        let name = quote_param(&file_name(&a.path));
        m.push_str(&format!(
            "--{boundary}\nContent-Type: text/x-patch; charset=UTF-8; name=\"{name}\"\n\
             Content-Disposition: attachment; filename=\"{name}\"\n\
             Content-Transfer-Encoding: base64\n\n"
        ));
        let encoded = b64(a.text.as_bytes());
        for line in encoded.as_bytes().chunks(76) {
            m.push_str(std::str::from_utf8(line).unwrap_or_default());
            m.push('\n');
        }
    }
    m.push_str(&format!("--{boundary}--\n"));
    m
}

/// "Encryption" on the Email page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtpEncryption {
    None,
    StartTls,
    Ssl,
}

/// The configured SMTP server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmtpServer {
    pub host: String,
    pub port: u32,
    pub encryption: SmtpEncryption,
}

/// One `git send-email` run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendEmail {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub from: Option<String>,
    pub server: Option<SmtpServer>,
    pub user: Option<String>,
    /// Patch files or message files, one mail each.
    pub files: Vec<PathBuf>,
}

/// `git send-email` arguments. `--suppress-cc=all`: the mail goes only to the
/// typed To and CC, as upstream's does.
pub fn send_email_args(req: &SendEmail) -> Vec<String> {
    let mut a = vec![
        s("send-email"),
        s("--confirm=never"),
        s("--suppress-cc=all"),
    ];
    if let Some(from) = &req.from {
        a.push(format!("--from={from}"));
    }
    if let Some(server) = &req.server {
        a.push(format!("--smtp-server={}", server.host));
        a.push(format!("--smtp-server-port={}", server.port));
        match server.encryption {
            SmtpEncryption::StartTls => a.push(s("--smtp-encryption=tls")),
            SmtpEncryption::Ssl => a.push(s("--smtp-encryption=ssl")),
            SmtpEncryption::None => {}
        }
    }
    if let Some(user) = &req.user {
        a.push(format!("--smtp-user={user}"));
    }
    for t in req.to.iter().filter(|t| !t.trim().is_empty()) {
        a.push(format!("--to={}", t.trim()));
    }
    for c in req.cc.iter().filter(|c| !c.trim().is_empty()) {
        a.push(format!("--cc={}", c.trim()));
    }
    // No `--`: send-email hands everything after it to `git format-patch` as revisions,
    // so the files would not be sent. A `./` prefix keeps a `-` file from being an option.
    a.extend(req.files.iter().map(|p| {
        let p = p.to_string_lossy();
        if p.starts_with('-') {
            format!("./{p}")
        } else {
            p.into_owned()
        }
    }));
    a
}

/// The sender, `<user.name> <<user.email>>`, when both are set.
pub fn sender(name: Option<&str>, email: Option<&str>) -> Option<String> {
    let name = name.map(str::trim).filter(|v| !v.is_empty())?;
    let email = email.map(str::trim).filter(|v| !v.is_empty())?;
    Some(format!("{name} <{email}>"))
}

/// The files a Format Patch run created, from its progress output
/// (`CAppUtils::SendPatchMail` reads them from the log): every trimmed line
/// ending in `.patch`, relative ones joined to `workdir`. The echoed command
/// line ends in `--` and the "Success" line does not end in `.patch`.
pub fn format_patch_files(output: &str, workdir: &Path) -> Vec<PathBuf> {
    output
        .lines()
        .map(str::trim)
        .filter(|l| l.ends_with(".patch"))
        .map(|l| workdir.join(l))
        .collect()
}

/// Splits a `;`-separated address field.
pub fn split_addresses(v: &str) -> Vec<String> {
    v.split([';', ','])
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(str::to_owned)
        .collect()
}

// ----- Network -------------------------------------------------------------

fn escape_userinfo(v: &str) -> String {
    let mut out = String::new();
    for c in v.chars() {
        match c {
            ':' | '@' | '/' | '%' => out.push_str(&format!("%{:02X}", c as u32)),
            _ => out.push(c),
        }
    }
    out
}

/// The global `http.proxy` value (`SetProxyPage.cpp:224-266`):
/// `http://[user[:pass]@]host[:port]`, or `None` to unset.
pub fn proxy_url(enabled: bool, host: &str, port: &str, user: &str, pass: &str) -> Option<String> {
    if !enabled || host.trim().is_empty() {
        return None;
    }
    let host = host.trim();
    let mut url = String::new();
    if !host.contains("://") {
        url.push_str("http://");
    }
    if !user.is_empty() {
        url.push_str(&escape_userinfo(user));
        if !pass.is_empty() {
            url.push(':');
            url.push_str(&escape_userinfo(pass));
        }
        url.push('@');
    }
    url.push_str(host);
    if let Ok(p) = port.trim().parse::<u16>()
        && p != 0
    {
        url.push_str(&format!(":{p}"));
    }
    Some(url)
}

// ----- Add / Clean -----------------------------------------------------------

/// "Add as Executable (+x)": `git update-index --add --chmod=+x -- <paths>`.
pub fn add_executable_args(paths: &[String]) -> Vec<Vec<String>> {
    let prefix = [s("update-index"), s("--add"), s("--chmod=+x"), s("--")];
    chunk_args(&prefix, paths)
}

/// "Add as Symlink": index mode 120000 for a file whose content is the link
/// target (`git update-index --add --cacheinfo 120000,<blob>,<path>`).
pub fn add_symlink_args(blob: &str, path: &str) -> Vec<String> {
    vec![
        s("update-index"),
        s("--add"),
        s("--cacheinfo"),
        format!("120000,{blob},{path}"),
    ]
}

/// Paths from `git clean -n` output ("Would remove x"), resolved against
/// `git submodule foreach` "Entering 'sub'" lines. Run with
/// `-c core.quotepath=false` so non-ASCII names are not escaped; names with `"` or `\`
/// still come C-style quoted and are unquoted here.
pub fn parse_clean_dry_run(out: &str) -> Vec<String> {
    let mut prefix = String::new();
    let mut paths = Vec::new();
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("Entering '") {
            prefix = format!("{}/", rest.trim_end_matches('\''));
        } else if let Some(p) = line.strip_prefix("Would remove ") {
            paths.push(format!("{prefix}{}", unquote_path(p).trim_end_matches('/')));
        }
    }
    paths
}

// ----- daemon / drag and drop ----------------------------------------------

/// `git daemon --verbose --export-all --base-path=<repo>`.
pub fn daemon_args(base: &Path) -> Vec<String> {
    vec![
        s("daemon"),
        s("--verbose"),
        s("--export-all"),
        format!("--base-path={}", base.to_string_lossy()),
    ]
}

/// `git mv -- <src> <dst>` (paths relative to the work tree).
pub fn mv_args(src: &str, dst: &str) -> Vec<String> {
    vec![s("mv"), s("--"), s(src), s(dst)]
}

/// Copies a file or directory tree (directories skip nested `.git`).
pub fn copy_recursive(from: &Path, to: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut copied = Vec::new();
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            if e.file_name() == ".git" {
                continue;
            }
            copied.extend(copy_recursive(&e.path(), &to.join(e.file_name()))?);
        }
    } else {
        std::fs::copy(from, to)?;
        copied.push(to.to_owned());
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svn_ref_and_args() {
        assert_eq!(
            svn_upstream("trunk:refs/remotes/origin/trunk\n").as_deref(),
            Some("remotes/origin/trunk")
        );
        assert_eq!(svn_upstream("nothing"), None);
        assert_eq!(svn_dcommit(true).join(" "), "svn dcommit --rmdir");
    }

    #[test]
    fn patch_subject_and_mailto() {
        let p = parse_patch(
            "From abc Mon Sep 17 00:00:00 2001\nFrom: A <a@b>\nSubject: [PATCH 1/2] Fix the\n thing\n\nbody line\n---\n",
        );
        assert_eq!(p.subject, "[PATCH 1/2] Fix the thing");
        assert_eq!(p.body, "body line\n---\n");
        let m = mailto(&["a@b.c".into()], &["d@e.f".into()], "Hi there", "x&y");
        assert_eq!(m, "mailto:a@b.c?cc=d@e.f&subject=Hi%20there&body=x%26y");
        assert_eq!(split_addresses("a@b; c@d,"), ["a@b", "c@d"]);
    }

    fn sources() -> Vec<MailSource> {
        vec![
            MailSource {
                path: PathBuf::from("/p/0001-one.patch"),
                text: "From x\nSubject: [PATCH 1/2] One\n\nbody one\n".into(),
            },
            MailSource {
                path: PathBuf::from("/p/0002-two.patch"),
                text: "From y\nSubject: [PATCH 2/2] Two\n\nbody two\n".into(),
            },
        ]
    }

    fn opts(kind: MailKind, combine: bool, attachment: bool) -> MailOptions {
        MailOptions {
            subject: "Typed".into(),
            attachment,
            combine,
            kind,
        }
    }

    fn mail(subject: &str, body: &str, attachments: &[&str]) -> Mail {
        Mail {
            subject: subject.into(),
            body: body.into(),
            attachments: attachments.iter().map(PathBuf::from).collect(),
        }
    }

    #[test]
    fn plan_mails_follows_upstream_for_every_mode() {
        let src = sources();
        let (one, two) = ("/p/0001-one.patch", "/p/0002-two.patch");
        use MailKind::{Patch, Text};
        assert_eq!(
            plan_mails(&src, &opts(Patch, false, false)),
            [
                mail("[PATCH 1/2] One", "body one\n", &[]),
                mail("[PATCH 2/2] Two", "body two\n", &[]),
            ]
        );
        assert_eq!(
            plan_mails(&src, &opts(Patch, false, true)),
            [
                mail("[PATCH 1/2] One", "", &[one]),
                mail("[PATCH 2/2] Two", "", &[two]),
            ]
        );
        assert_eq!(
            plan_mails(&src, &opts(Patch, true, false)),
            [mail("Typed", "body one\nbody two\n", &[])]
        );
        assert_eq!(
            plan_mails(&src, &opts(Patch, true, true)),
            [mail(
                "Typed",
                "[PATCH 1/2] One\n[PATCH 2/2] Two\n",
                &[one, two]
            )]
        );
        assert_eq!(
            plan_mails(&src, &opts(Text, false, false)),
            [
                mail("Typed", &src[0].text, &[]),
                mail("Typed", &src[1].text, &[]),
            ]
        );
        assert_eq!(
            plan_mails(&src, &opts(Text, false, true)),
            [mail("Typed", "", &[one]), mail("Typed", "", &[two])]
        );
        assert_eq!(
            plan_mails(&src, &opts(Text, true, false)),
            [mail(
                "Typed",
                &format!(
                    "0001-one.patch:\n{}\n0002-two.patch:\n{}\n",
                    src[0].text, src[1].text
                ),
                &[]
            )]
        );
        assert_eq!(
            plan_mails(&src, &opts(Text, true, true)),
            [mail("Typed", "", &[one, two])]
        );
    }

    #[test]
    fn only_single_inline_patches_are_sent_as_is() {
        assert!(send_as_is(&opts(MailKind::Patch, false, false)));
        assert!(!send_as_is(&opts(MailKind::Patch, true, false)));
        assert!(!send_as_is(&opts(MailKind::Patch, false, true)));
        assert!(!send_as_is(&opts(MailKind::Text, false, false)));
    }

    #[test]
    fn renders_an_inline_message() {
        let m = render_message(&mail("Hello", "line\n", &[]), &[], "B");
        assert_eq!(
            m,
            "Subject: Hello\nMIME-Version: 1.0\nContent-Type: text/plain; charset=UTF-8\n\
             Content-Transfer-Encoding: 8bit\n\nline\n"
        );
    }

    #[test]
    fn renders_attachments_as_base64_parts() {
        use base64::Engine;
        let src = sources();
        let m = render_message(
            &mail("S", "list", &["/p/0001-one.patch", "/p/0002-two.patch"]),
            &src,
            "koopagit-1f",
        );
        let lines: Vec<&str> = m.split('\n').collect();
        assert_eq!(
            lines[..10],
            [
                "Subject: S",
                "MIME-Version: 1.0",
                "Content-Type: multipart/mixed; boundary=\"koopagit-1f\"",
                "",
                "--koopagit-1f",
                "Content-Type: text/plain; charset=UTF-8",
                "Content-Transfer-Encoding: 8bit",
                "",
                "list",
                "--koopagit-1f",
            ]
        );
        assert_eq!(
            lines[10..14],
            [
                "Content-Type: text/x-patch; charset=UTF-8; name=\"0001-one.patch\"",
                "Content-Disposition: attachment; filename=\"0001-one.patch\"",
                "Content-Transfer-Encoding: base64",
                "",
            ]
        );
        assert!(m.ends_with("--koopagit-1f--\n"), "{m}");
        // Each part's base64 lines decode back to the file.
        let parts: Vec<&str> = m.split("--koopagit-1f").collect();
        for (part, s) in parts[2..4].iter().zip(&src) {
            let b64: String = part
                .split("\n\n")
                .nth(1)
                .unwrap()
                .lines()
                .inspect(|l| assert!(l.len() <= 76))
                .collect();
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(b64)
                .unwrap();
            assert_eq!(bytes, s.text.as_bytes());
        }
        // Long text wraps at 76 characters.
        let long = MailSource {
            path: PathBuf::from("/p/l.patch"),
            text: "x".repeat(200),
        };
        let m = render_message(&mail("S", "", &["/p/l.patch"]), &[long], "B");
        assert!(m.lines().any(|l| l.len() == 76), "{m}");
    }

    #[test]
    fn encodes_non_ascii_subjects_and_escapes_file_names() {
        let subject = "Grüße ".repeat(10);
        let m = render_message(&mail(&subject, "", &[]), &[], "B");
        let header = m.split("\nMIME-Version").next().unwrap();
        let words: Vec<&str> = header
            .trim_start_matches("Subject: ")
            .split("\n ")
            .collect();
        assert!(words.len() > 1, "{header}");
        let mut decoded = Vec::new();
        for w in &words {
            assert!(w.len() <= 75, "{w}");
            let b64 = w
                .strip_prefix("=?UTF-8?B?")
                .and_then(|w| w.strip_suffix("?="))
                .unwrap();
            use base64::Engine;
            let part = base64::engine::general_purpose::STANDARD
                .decode(b64)
                .unwrap();
            assert!(
                String::from_utf8(part.clone()).is_ok(),
                "split inside a character"
            );
            decoded.extend(part);
        }
        assert_eq!(String::from_utf8(decoded).unwrap(), subject);

        // A backslash is a folder separator on Windows, so the rendered
        // message only carries a `"`; the backslash escape is checked on
        // the quoting itself.
        let odd = MailSource {
            path: PathBuf::from("/p/a\"b.patch"),
            text: "x".into(),
        };
        let m = render_message(&mail("S", "", &["/p/a\"b.patch"]), &[odd], "B");
        assert!(m.contains("filename=\"a\\\"b.patch\""), "{m}");
        assert_eq!(quote_param("a\"b\\c"), "a\\\"b\\\\c");
    }

    fn req() -> SendEmail {
        SendEmail {
            to: vec!["a@b".into(), " ".into()],
            cc: vec![],
            from: None,
            server: None,
            user: None,
            files: vec![PathBuf::from("/p/0001.patch"), PathBuf::from("-x.patch")],
        }
    }

    #[test]
    fn send_email_arguments() {
        let all = |r: &SendEmail| send_email_args(r).join(" ");
        let mut r = req();
        assert_eq!(
            all(&r),
            "send-email --confirm=never --suppress-cc=all --to=a@b /p/0001.patch ./-x.patch"
        );
        r.server = Some(SmtpServer {
            host: "smtp.x".into(),
            port: 587,
            encryption: SmtpEncryption::StartTls,
        });
        assert_eq!(
            all(&r),
            "send-email --confirm=never --suppress-cc=all --smtp-server=smtp.x \
             --smtp-server-port=587 --smtp-encryption=tls --to=a@b /p/0001.patch ./-x.patch"
        );
        r.server = Some(SmtpServer {
            host: "smtp.x".into(),
            port: 465,
            encryption: SmtpEncryption::Ssl,
        });
        r.from = Some("Me <me@x>".into());
        r.user = Some("me".into());
        assert_eq!(
            all(&r),
            "send-email --confirm=never --suppress-cc=all --from=Me <me@x> --smtp-server=smtp.x \
             --smtp-server-port=465 --smtp-encryption=ssl --smtp-user=me --to=a@b \
             /p/0001.patch ./-x.patch"
        );
        let cc_only = SendEmail {
            to: vec![],
            cc: vec![" c@d ".into(), "".into()],
            ..req()
        };
        assert_eq!(
            all(&cc_only),
            "send-email --confirm=never --suppress-cc=all --cc=c@d /p/0001.patch ./-x.patch"
        );
        for a in send_email_args(&r).iter().chain(&send_email_args(&cc_only)) {
            assert!(
                !a.starts_with("--compose")
                    && !a.starts_with("--subject")
                    && !a.starts_with("--attach"),
                "{a}"
            );
        }
    }

    #[test]
    fn format_patch_output_names_the_created_files() {
        let out = "git format-patch -o out --end-of-options HEAD~2..HEAD --\n\
                   out/0001-one.patch\n\
                   out/0002-two.patch\n\
                   Success (12 ms @ 10:00:00)\n";
        assert_eq!(
            format_patch_files(out, Path::new("/r")),
            [
                PathBuf::from("/r/out/0001-one.patch"),
                PathBuf::from("/r/out/0002-two.patch")
            ]
        );
        let abs = "git format-patch -o /x/p -2 --\n/x/p/0001-a.patch\r\nSuccess (1 ms @ 1)\n";
        assert_eq!(
            format_patch_files(abs, Path::new("/r")),
            [PathBuf::from("/x/p/0001-a.patch")]
        );
    }

    #[test]
    fn format_patch_files_match_what_git_writes() {
        let (dir, repo) = crate::repo::tests::fixture();
        std::fs::write(dir.path().join("b.txt"), "b\n").unwrap();
        repo.git().run(["add", "b.txt"]).unwrap();
        repo.git().run(["commit", "-q", "-m", "second"]).unwrap();
        let args = crate::extras::format_patch_args(
            false,
            "out dir",
            &crate::extras::PatchRange::Number(2),
        );
        let stdout = repo.git().run(args).unwrap();
        let mut found = format_patch_files(&stdout, dir.path());
        found.sort();
        let mut created: Vec<PathBuf> = std::fs::read_dir(dir.path().join("out dir"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        created.sort();
        assert_eq!(created.len(), 2);
        assert_eq!(
            found
                .iter()
                .map(|p| p.canonicalize().unwrap())
                .collect::<Vec<_>>(),
            created
                .iter()
                .map(|p| p.canonicalize().unwrap())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn sender_needs_name_and_email() {
        assert_eq!(
            sender(Some("A B"), Some("a@b")).as_deref(),
            Some("A B <a@b>")
        );
        assert_eq!(sender(Some("A"), None), None);
        assert_eq!(sender(Some(" "), Some("a@b")), None);
    }

    #[test]
    fn proxy() {
        assert_eq!(proxy_url(false, "h", "", "", ""), None);
        assert_eq!(
            proxy_url(true, "proxy.local", "3128", "u@x", "p:w").as_deref(),
            Some("http://u%40x:p%3Aw@proxy.local:3128")
        );
        assert_eq!(
            proxy_url(true, "socks5://h", "", "", "").as_deref(),
            Some("socks5://h")
        );
    }

    #[test]
    fn refs_containing_and_copy() {
        let (dir, repo) = crate::repo::tests::fixture();
        repo.git().run(["tag", "v1"]).unwrap();
        repo.git().run(["branch", "side"]).unwrap();
        let head = repo.head_id().unwrap().unwrap();
        let mut refs = repo.refs_containing(&head).unwrap();
        refs.sort();
        assert_eq!(refs, ["main", "side", "tags/v1"]);
        assert!(repo.is_clean());
        assert!(repo.is_ancestor(&head, "HEAD").unwrap());
        let src = dir.path().join("d");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("sub/f"), "x").unwrap();
        let copied = copy_recursive(&src, &dir.path().join("e")).unwrap();
        assert_eq!(copied.len(), 1);
        assert_eq!(daemon_args(Path::new("/r"))[3], "--base-path=/r");
    }

    #[test]
    fn clean_dry_run_and_add_modes() {
        let out = "Would remove a.log\nWould remove dir/\nEntering 'sub'\nWould remove x\n";
        assert_eq!(parse_clean_dry_run(out), ["a.log", "dir", "sub/x"]);
        let quoted = "Would remove \"a\\\\b.txt\"\nWould remove \"q\\\"d/\"\n";
        assert_eq!(parse_clean_dry_run(quoted), ["a\\b.txt", "q\"d"]);
        assert_eq!(
            add_executable_args(&["run.sh".into()]),
            [["update-index", "--add", "--chmod=+x", "--", "run.sh"]]
        );
        assert_eq!(add_symlink_args("abc", "l")[3], "120000,abc,l");
    }
}
