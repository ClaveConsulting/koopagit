//! `/command:about`: the About dialog (`AboutDlg.cpp`, `IDD_ABOUT`).

use std::path::{Path, PathBuf};

use koopagit_core::git_cli;
use koopagit_core::launcher::Invocation;
use koopagit_core::startup::GitProbe;
use slint::ComponentHandle;

use crate::{AboutDialog, DialogResult, msgbox};

/// The "Version Information" text: the KoopaGit version, the folder that holds
/// the launcher, and the git version with its path.
pub fn about_text(version: &str, exe_dir: &Path, git: &GitProbe, git_path: &Path) -> String {
    let git = match git {
        GitProbe::Version { line, .. } => format!("{line} ({})", git_path.display()),
        GitProbe::NotFound => format!("git not found ({})", git_path.display()),
        GitProbe::Unreadable(output) => format!("git not found ({})", output.trim()),
    };
    format!("KoopaGit {version}\n({})\n{git}", exe_dir.display())
}

/// Shows the About dialog. Always exits with 0.
pub fn run() -> DialogResult<i32> {
    let dlg = AboutDialog::new()?;
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_owned))
        .unwrap_or_else(|| PathBuf::from("."));
    let git_path = git_cli::resolve_exe();
    dlg.set_version_text(
        about_text(
            env!("CARGO_PKG_VERSION"),
            &exe_dir,
            &git_cli::probe(&git_path),
            &git_path,
        )
        .into(),
    );
    {
        let weak = dlg.as_weak();
        dlg.on_ok(move || {
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
    }
    dlg.on_check_updates(|| {
        crate::spawn_launcher(&Invocation::new("updatecheck").with_switch("visible"));
    });
    dlg.on_visit_website(|| {
        let url = env!("CARGO_PKG_REPOSITORY");
        if koopagit_core::process::spawn_detached(&mut crate::help::browser_command(url)).is_err() {
            msgbox::info("KoopaGit", url);
        }
    });
    crate::window::prepare(&dlg);
    dlg.run()?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_information_lines() {
        let git = GitProbe::Version {
            major: 2,
            minor: 43,
            line: "git version 2.43.0".into(),
        };
        assert_eq!(
            about_text(
                "0.1.0",
                Path::new("/opt/koopagit"),
                &git,
                Path::new("/usr/bin/git")
            ),
            "KoopaGit 0.1.0\n(/opt/koopagit)\ngit version 2.43.0 (/usr/bin/git)"
        );
        assert_eq!(
            about_text(
                "0.1.0",
                Path::new("/opt/koopagit"),
                &GitProbe::NotFound,
                Path::new("git")
            ),
            "KoopaGit 0.1.0\n(/opt/koopagit)\ngit not found (git)"
        );
        assert_eq!(
            about_text(
                "0.1.0",
                Path::new("/opt/koopagit"),
                &GitProbe::Unreadable("hello".into()),
                Path::new("/x/git")
            ),
            "KoopaGit 0.1.0\n(/opt/koopagit)\ngit not found (hello)"
        );
    }
}
