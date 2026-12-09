//! `/command:sendmail` — the Send Patch dialog (`CSendMailDlg`,
//! `CAppUtils::SendPatchMail`).
//!
//! Delivery: SMTP (direct or configured) goes through `git send-email` with the
//! Email settings page's server; MAPI (or a missing `git send-email`) opens the
//! default mail client with a `mailto:` link. See `docs/divergences.md`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use koopagit_core::misccmds::{
    self, Mail, MailKind, MailOptions, MailSource, SendEmail, SmtpEncryption, SmtpServer,
};
use koopagit_core::settings::Settings;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::refs::run_job;
use crate::{Context, DialogResult, MailPatchRow, SendMailDialog, msgbox, spawn_launcher};

pub const DELIVERY_KEY: &str = r"TortoiseProc\SendMail\DeliveryType";
const ADDRESS_HISTORY: &str = r"TortoiseProc\EmailAddress";

/// `TortoiseProc\SendMail\DeliveryType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    SmtpDirect,
    Mapi,
    SmtpConfigured,
}

impl Delivery {
    pub fn from_settings(s: &Settings) -> Self {
        match s.dword(DELIVERY_KEY, 0) {
            1 => Delivery::Mapi,
            2 => Delivery::SmtpConfigured,
            _ => Delivery::SmtpDirect,
        }
    }
}

/// What the dialog decided.
struct Request {
    to: Vec<String>,
    cc: Vec<String>,
    opts: MailOptions,
    files: Vec<PathBuf>,
}

/// The configured SMTP server, and the login when "SMTP Server requires
/// authentication" is on.
fn smtp_options(s: &Settings) -> (Option<SmtpServer>, Option<String>) {
    let host = s.string(r"TortoiseProc\SendMail\Address", "");
    let server = (!host.is_empty()).then(|| SmtpServer {
        host,
        port: s.dword(r"TortoiseProc\SendMail\Port", 25),
        encryption: match s.dword(r"TortoiseProc\SendMail\Encryption", 0) {
            1 => SmtpEncryption::StartTls,
            2 => SmtpEncryption::Ssl,
            _ => SmtpEncryption::None,
        },
    });
    let user = s
        .bool(r"TortoiseProc\SendMail\AuthenticationRequired", false)
        .then(|| {
            s.string(r"TortoiseProc\SendMail\Login", "")
                .trim()
                .to_owned()
        })
        .filter(|l| !l.is_empty());
    (server, user)
}

fn has_send_email(ctx: &Context) -> bool {
    ctx.repo
        .git()
        .output(["send-email", "--dump-aliases"])
        .is_ok_and(|o| o.success())
}

fn open_url(url: &str) -> bool {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    koopagit_core::process::spawn_detached(std::process::Command::new(opener).arg(url)).is_ok()
}

/// The checked files with their text; `Err` names a file that cannot be read.
fn read_sources(files: &[PathBuf]) -> Result<Vec<MailSource>, String> {
    files
        .iter()
        .map(|p| match std::fs::read(p) {
            Ok(bytes) => Ok(MailSource {
                path: p.clone(),
                text: String::from_utf8_lossy(&bytes).into_owned(),
            }),
            Err(e) => Err(format!("{}: {e}", p.display())),
        })
        .collect()
}

/// The `mailto:` route: the body, then one `(attach: <path>)` line per attachment.
fn mailto_body(mail: &Mail) -> String {
    let mut body = mail.body.clone();
    for a in &mail.attachments {
        if !body.is_empty() && !body.ends_with('\n') {
            body.push('\n');
        }
        body.push_str(&format!("(attach: {})\n", a.display()));
    }
    body
}

/// The message files for the SMTP route, in mail order.
fn write_messages(mails: &[Mail], sources: &[MailSource]) -> std::io::Result<Vec<PathBuf>> {
    use std::io::Write;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let boundary = format!("koopagit-{nanos:x}");
    let mut files = Vec::new();
    for mail in mails {
        let attachments: Vec<MailSource> = mail
            .attachments
            .iter()
            .filter_map(|p| sources.iter().find(|s| &s.path == p).cloned())
            .collect();
        let (path, mut f) = koopagit_core::tempfiles::new_file("mail", ".eml")?;
        f.write_all(misccmds::render_message(mail, &attachments, &boundary).as_bytes())?;
        files.push(path);
    }
    Ok(files)
}

/// `/command:sendmail /path:<patch>*<patch>...`.
pub fn run(ctx: &mut Context) -> DialogResult<i32> {
    let files: Vec<PathBuf> = ctx.paths.iter().filter(|p| p.is_file()).cloned().collect();
    send(ctx, files, MailKind::Patch)
}

/// The arguments that open `patch` in KoopaGitUDiff (`koopagit-merge /diff:`),
/// as Apply Patches does.
fn preview_args(patch: &str) -> Vec<String> {
    vec![format!("/diff:{patch}")]
}

/// The Send Patch dialog for `files`, then the mails (`CAppUtils::SendPatchMail`
/// with `CSendMailPatch`, or `CSendMailCombineable` for `MailKind::Text`).
/// Returns 0 when the mails went out, 1 on Cancel or a failure.
pub fn send(ctx: &mut Context, patches: Vec<PathBuf>, kind: MailKind) -> DialogResult<i32> {
    let delivery = Delivery::from_settings(&ctx.settings);
    let dlg = SendMailDialog::new()?;
    dlg.set_dialog_title(ctx.window_title("Send Patch").into());
    let rows: Vec<MailPatchRow> = patches
        .iter()
        .map(|p| MailPatchRow {
            checked: true,
            path: p.to_string_lossy().into_owned().into(),
        })
        .collect();
    let model = Rc::new(VecModel::from(rows));
    dlg.set_patches(ModelRc::from(model.clone()));
    dlg.set_custom_subject(kind == MailKind::Text);
    if kind == MailKind::Patch
        && let [only] = patches.as_slice()
        && let Ok(t) = std::fs::read_to_string(only)
    {
        dlg.set_subject(misccmds::parse_patch(&t).subject.into());
    }
    let via_mailto = delivery == Delivery::Mapi || !has_send_email(ctx);
    dlg.set_delivery_note(
        if via_mailto {
            "The patches are handed to your default mail client (mailto:); attachments must be added there."
        } else {
            "The patches are sent with git send-email (configure the server under Settings > Network > Email)."
        }
        .into(),
    );
    let history = ctx.settings.history(ADDRESS_HISTORY, "email");
    if let Some(last) = history.first() {
        dlg.set_to(last.as_str().into());
    }
    dlg.set_address_history(ModelRc::new(VecModel::from(
        history
            .iter()
            .map(|h| slint::SharedString::from(h.as_str()))
            .collect::<Vec<_>>(),
    )));

    let request: Rc<RefCell<Option<Request>>> = Rc::default();
    {
        let model = model.clone();
        dlg.on_patch_toggled(move |i, c| {
            if let Some(mut r) = model.row_data(i as usize) {
                r.checked = c;
                model.set_row_data(i as usize, r);
            }
        });
    }
    {
        let model = model.clone();
        dlg.on_patch_activated(move |i| {
            if let Some(r) = model.row_data(i as usize) {
                let exe = crate::diffcmd::sibling_exe("koopagit-merge");
                if let Err(e) = koopagit_core::process::spawn_detached(
                    std::process::Command::new(exe).args(preview_args(r.path.as_str())),
                ) {
                    eprintln!("koopagit: {e}");
                }
            }
        });
    }
    {
        let workdir = ctx.repo.workdir().to_owned();
        dlg.on_email_settings(move || {
            spawn_launcher(
                &koopagit_core::launcher::Invocation::new("settings")
                    .with_paths([workdir.clone()])
                    .with("page", "smtp"),
            );
        });
    }
    dlg.on_combine_toggled(|| {});
    {
        let weak = dlg.as_weak();
        let request = request.clone();
        let model = model.clone();
        dlg.on_send(move || {
            let Some(d) = weak.upgrade() else { return };
            let to = misccmds::split_addresses(d.get_to().as_str());
            let cc = misccmds::split_addresses(d.get_cc().as_str());
            if to.is_empty() && cc.is_empty() && delivery != Delivery::Mapi {
                d.set_notice_text("Email Address To and CC can't empty at the same time.".into());
                return;
            }
            let files: Vec<PathBuf> = model
                .iter()
                .filter(|r| r.checked)
                .map(|r| PathBuf::from(r.path.as_str()))
                .collect();
            if files.is_empty() {
                d.set_notice_text("Select at least one patch.".into());
                return;
            }
            *request.borrow_mut() = Some(Request {
                to,
                cc,
                opts: MailOptions {
                    subject: d.get_subject().to_string(),
                    attachment: d.get_attachment(),
                    combine: d.get_combine(),
                    kind,
                },
                files,
            });
            let _ = d.hide();
        });
    }
    {
        let weak = dlg.as_weak();
        dlg.on_cancel(move || {
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
    }
    crate::window::prepare(&dlg);
    dlg.run()?;
    let Some(req) = request.take() else {
        return Ok(1);
    };
    for a in req.to.iter().chain(req.cc.iter()) {
        ctx.settings
            .push_history(ADDRESS_HISTORY, "email", a, 0xFFFF);
    }
    let _ = ctx.settings.save();

    let sources = match read_sources(&req.files) {
        Ok(s) => s,
        Err(e) => {
            msgbox::error("Send Patch", &e);
            return Ok(1);
        }
    };
    let mails = misccmds::plan_mails(&sources, &req.opts);
    if via_mailto {
        for mail in &mails {
            let url = misccmds::mailto(&req.to, &req.cc, &mail.subject, &mailto_body(mail));
            if !open_url(&url) {
                msgbox::error("Send Patch", "Could not open the default mail client.");
                return Ok(1);
            }
        }
        return Ok(0);
    }
    let files = if misccmds::send_as_is(&req.opts) {
        req.files.clone()
    } else {
        write_messages(&mails, &sources)?
    };
    let (server, user) = smtp_options(&ctx.settings);
    let from = misccmds::sender(
        ctx.repo.config_get("user.name").as_deref(),
        ctx.repo.config_get("user.email").as_deref(),
    );
    let args = misccmds::send_email_args(&SendEmail {
        to: req.to,
        cc: req.cc,
        from,
        server,
        user,
        files,
    });
    // `--smtp-user` makes git ask `git credential fill` for the password, which
    // asks through GIT_ASKPASS (koopagit-askpass). KoopaGit stores nothing.
    let ok = run_job(ctx, "Send Patch", vec![args], vec![])?;
    Ok(if ok { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_opens_as_a_file_in_udiff() {
        assert_eq!(preview_args("/p/0001 x.patch"), ["/diff:/p/0001 x.patch"]);
    }

    #[test]
    fn mailto_body_lists_attachments() {
        let m = Mail {
            subject: "S".into(),
            body: "a".into(),
            attachments: vec![PathBuf::from("/p/1.patch"), PathBuf::from("/p/2.patch")],
        };
        assert_eq!(
            mailto_body(&m),
            "a\n(attach: /p/1.patch)\n(attach: /p/2.patch)\n"
        );
    }

    #[test]
    fn smtp_options_from_settings() {
        let mut s = Settings::default();
        assert_eq!(smtp_options(&s), (None, None));
        s.set(r"TortoiseProc\SendMail\Address", "smtp.x");
        for (code, enc) in [
            (0, SmtpEncryption::None),
            (1, SmtpEncryption::StartTls),
            (2, SmtpEncryption::Ssl),
        ] {
            s.set(r"TortoiseProc\SendMail\Encryption", code);
            assert_eq!(
                smtp_options(&s).0,
                Some(SmtpServer {
                    host: "smtp.x".into(),
                    port: 25,
                    encryption: enc
                })
            );
        }
        s.set(r"TortoiseProc\SendMail\Port", 587);
        assert_eq!(smtp_options(&s).0.unwrap().port, 587);
        // Authentication off: the login is not sent.
        s.set(r"TortoiseProc\SendMail\Login", "me");
        assert_eq!(smtp_options(&s).1, None);
        s.set(r"TortoiseProc\SendMail\AuthenticationRequired", 1);
        assert_eq!(smtp_options(&s).1.as_deref(), Some("me"));
        s.set(r"TortoiseProc\SendMail\Login", "  ");
        assert_eq!(smtp_options(&s).1, None);
        assert_eq!(Delivery::from_settings(&s), Delivery::SmtpDirect);
    }

    #[test]
    fn message_files_are_written_in_mail_order() {
        let src = vec![MailSource {
            path: PathBuf::from("/p/1.patch"),
            text: "x".into(),
        }];
        let mails = vec![
            Mail {
                subject: "one".into(),
                body: "b".into(),
                attachments: vec![],
            },
            Mail {
                subject: "two".into(),
                body: String::new(),
                attachments: vec![PathBuf::from("/p/1.patch")],
            },
        ];
        let files = write_messages(&mails, &src).unwrap();
        let texts: Vec<String> = files
            .iter()
            .map(|f| std::fs::read_to_string(f).unwrap())
            .collect();
        assert!(texts[0].starts_with("Subject: one\n"));
        assert!(texts[1].starts_with("Subject: two\n"));
        assert!(texts[1].contains("filename=\"1.patch\""));
        for f in files {
            let _ = std::fs::remove_file(f);
        }
    }
}
