//! `koopagit-askpass`: the program git and ssh run to ask for credentials
//! (TortoiseGit's `src/SshAskPass`). It gets the prompt as its arguments, shows
//! it, and writes the answer to stdout. What the user types goes nowhere else.

use std::cell::RefCell;
use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;

use slint::ComponentHandle;

use crate::{AskPassDialog, msgbox};

/// The prompt used when git or ssh passes none (SshAskPass `g_Promptphrase`).
pub const DEFAULT_PROMPT: &str = "Enter your OpenSSH passphrase:";

/// Title of the text box (SshAskPass `IDD_ASK_PASSWORD`).
const TEXT_TITLE: &str = "KoopaGit - git CLI stdin wrapper";
/// Title of ssh's unknown host key question.
const HOST_KEY_TITLE: &str = "KoopaGit - Git CLI stdin wrapper";
/// Title of Git for Windows' "Should I try again?" question.
const RETRY_TITLE: &str = "KoopaGit - Git CLI yes/no wrapper";

/// What the helper shows for a prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptKind {
    /// ssh's unknown host key question ("(yes/no" in the prompt).
    HostKey,
    /// Git for Windows' "Should I try again?" question.
    Retry,
    /// A text box; `masked` unless the prompt lacks "pass".
    Text { masked: bool },
}

/// The prompt to show: `prompt`, or [`DEFAULT_PROMPT`] when it is blank.
fn effective(prompt: &str) -> &str {
    if prompt.trim().is_empty() {
        DEFAULT_PROMPT
    } else {
        prompt
    }
}

/// SshAskPass's checks, in its order, ignoring case.
pub fn classify(prompt: &str) -> PromptKind {
    let lower = effective(prompt).to_lowercase();
    if lower.contains("(yes/no") {
        PromptKind::HostKey
    } else if lower.contains("should i try again?") {
        PromptKind::Retry
    } else {
        PromptKind::Text {
            masked: lower.contains("pass"),
        }
    }
}

/// What the user did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Text(String),
    Yes,
    No,
    Cancel,
}

/// The bytes to write to stdout and the exit code, for a prompt kind and a reply.
/// A text box's Cancel writes nothing and exits 1, where SshAskPass writes a
/// newline and exits -1 (docs/divergences.md); git and ssh read both as a cancel.
pub fn output(kind: &PromptKind, reply: Reply) -> (Vec<u8>, u8) {
    match (kind, reply) {
        (PromptKind::Text { .. }, Reply::Text(s)) => {
            let mut bytes = s.into_bytes();
            bytes.push(b'\n');
            (bytes, 0)
        }
        (PromptKind::Text { .. }, _) => (Vec::new(), 1),
        (PromptKind::HostKey, Reply::Yes) => (b"yes".to_vec(), 0),
        (PromptKind::HostKey, _) => (b"no".to_vec(), 0),
        (PromptKind::Retry, Reply::Yes) => (Vec::new(), 0),
        (PromptKind::Retry, _) => (Vec::new(), 1),
    }
}

/// Shows the prompt, writes the answer to stdout and returns the exit code.
pub fn run(prompt: &str) -> u8 {
    let prompt = effective(prompt);
    let kind = classify(prompt);
    let reply = match kind {
        PromptKind::HostKey => yes_no(HOST_KEY_TITLE, prompt),
        PromptKind::Retry => yes_no(RETRY_TITLE, prompt),
        PromptKind::Text { masked } => match ask_text(prompt, masked) {
            Ok(reply) => reply,
            Err(e) => {
                eprintln!("koopagit-askpass: {e}");
                return 1;
            }
        },
    };
    let (bytes, code) = output(&kind, reply);
    let mut stdout = std::io::stdout().lock();
    if stdout
        .write_all(&bytes)
        .and_then(|()| stdout.flush())
        .is_err()
    {
        return 1;
    }
    code
}

/// A Yes / No message box; closing it, or a message box that cannot open, is No.
fn yes_no(title: &str, prompt: &str) -> Reply {
    match msgbox::ask_default(title, prompt, &["Yes", "No"], 0) {
        Some(0) => Reply::Yes,
        _ => Reply::No,
    }
}

/// The text box. OK gives the text; Cancel, Escape and closing the window give
/// [`Reply::Cancel`].
fn ask_text(prompt: &str, masked: bool) -> Result<Reply, slint::PlatformError> {
    let dlg = AskPassDialog::new()?;
    dlg.set_dialog_title(TEXT_TITLE.into());
    dlg.set_prompt(prompt.into());
    dlg.set_masked(masked);
    let reply = Rc::new(RefCell::new(Reply::Cancel));
    {
        let reply = reply.clone();
        let weak = dlg.as_weak();
        dlg.on_ok(move || {
            let Some(d) = weak.upgrade() else { return };
            *reply.borrow_mut() = Reply::Text(d.get_value().into());
            // Slint keeps its own copies; this only drops the dialog's.
            d.set_value("".into());
            let _ = d.hide();
        });
    }
    {
        let weak = dlg.as_weak();
        dlg.on_cancel(move || {
            if let Some(d) = weak.upgrade() {
                d.set_value("".into());
                let _ = d.hide();
            }
        });
    }
    crate::window::prepare(&dlg);
    centre(&dlg);
    dlg.run()?;
    Ok(reply.replace(Reply::Cancel))
}

/// Centres the window on the primary monitor once it exists. Its size and
/// position are not remembered.
fn centre(dlg: &AskPassDialog) {
    let weak = dlg.as_weak();
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        use slint::winit_030::WinitWindowAccessor;
        let Some(d) = weak.upgrade() else { return };
        let target = d.window().with_winit_window(|w| {
            let monitor = w.primary_monitor().or_else(|| w.current_monitor())?;
            let (p, s) = (monitor.position(), monitor.size());
            let size = w.outer_size();
            Some(slint::PhysicalPosition::new(
                p.x + (s.width.saturating_sub(size.width) / 2) as i32,
                p.y + (s.height.saturating_sub(size.height) / 2) as i32,
            ))
        });
        if let Some(Some(pos)) = target {
            d.window().set_position(pos);
        }
    });
}

/// `koopagit-askpass` next to the running program, when that file exists.
pub fn helper_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe
        .parent()?
        .join(format!("koopagit-askpass{}", std::env::consts::EXE_SUFFIX));
    path.is_file().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(prompt: &str) -> PromptKind {
        classify(prompt)
    }

    #[test]
    fn classify_matches_sshaskpass() {
        assert_eq!(
            kind("Username for 'https://example.com': "),
            PromptKind::Text { masked: false }
        );
        for masked in [
            "Password for 'https://u@example.com': ",
            "Enter passphrase for key '/home/u/.ssh/id_ed25519': ",
            "u@host's password: ",
            "",
            "  ",
            "PASSWORD for 'https://u@example.com': ",
        ] {
            assert_eq!(
                kind(masked),
                PromptKind::Text { masked: true },
                "{masked:?}"
            );
        }
        let host_key = "The authenticity of host 'example.com (1.2.3.4)' can't be established.\n\
            ED25519 key fingerprint is SHA256:abc.\n\
            Are you sure you want to continue connecting (yes/no/[fingerprint])? ";
        assert_eq!(kind(host_key), PromptKind::HostKey);
        assert_eq!(kind(&host_key.to_uppercase()), PromptKind::HostKey);
        assert_eq!(
            kind("Unlink of file 'a' failed. Should I try again? (y/n) "),
            PromptKind::Retry
        );
        assert_eq!(
            kind("UNLINK OF FILE 'A' FAILED. SHOULD I TRY AGAIN? (Y/N) "),
            PromptKind::Retry
        );
    }

    #[test]
    fn output_matches_the_table() {
        let text = PromptKind::Text { masked: true };
        assert_eq!(
            output(&text, Reply::Text("s3cret".into())),
            (b"s3cret\n".to_vec(), 0)
        );
        assert_eq!(output(&text, Reply::Cancel), (Vec::new(), 1));
        let host = PromptKind::HostKey;
        assert_eq!(output(&host, Reply::Yes), (b"yes".to_vec(), 0));
        assert_eq!(output(&host, Reply::No), (b"no".to_vec(), 0));
        assert_eq!(output(&host, Reply::Cancel), (b"no".to_vec(), 0));
        let retry = PromptKind::Retry;
        assert_eq!(output(&retry, Reply::Yes), (Vec::new(), 0));
        assert_eq!(output(&retry, Reply::No), (Vec::new(), 1));
        assert_eq!(output(&retry, Reply::Cancel), (Vec::new(), 1));
    }

    #[test]
    fn helper_path_is_none_without_the_binary() {
        // A test binary lives in target/<profile>/deps, where no koopagit-askpass sits.
        assert_eq!(helper_path(), None);
    }
}
