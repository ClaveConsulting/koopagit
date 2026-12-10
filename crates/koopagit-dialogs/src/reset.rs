//! `CResetDlg` / `CAppUtils::GitReset`: "Reset <branch> to this...".
//!
//! There is no `/command:` for reset upstream; it opens from the Log, RefLog
//! and Browse References dialogs, so it is shown non-blocking inside their
//! event loop.

use std::path::{Path, PathBuf};

use koopagit_core::Repo;
use koopagit_core::commands::{self, ResetType};
use koopagit_core::git_cli::Git;
use koopagit_core::launcher::Invocation;
use slint::ComponentHandle;

use crate::progress::{Check, EndRules, PostAction, ProgressJob, When};
use crate::refs::{Versions, string_model};
use crate::{ResetDialog, keep_alive, spawn_launcher};

/// The Branch/Tag/Commit lists of the "choose version" block.
fn versions(repo: Option<&Repo>) -> Versions {
    let Some(repo) = repo else {
        return Versions::default();
    };
    let mut branches = repo.local_branches().unwrap_or_default();
    branches.extend(
        repo.remote_branches()
            .unwrap_or_default()
            .into_iter()
            .map(|b| format!("remotes/{b}")),
    );
    Versions {
        branches,
        tags: repo.tags().unwrap_or_default(),
    }
}

fn reset_type(i: i32) -> ResetType {
    match i {
        0 => ResetType::Soft,
        2 => ResetType::Hard,
        _ => ResetType::Mixed,
    }
}

/// The reset of `CAppUtils::GitReset` with its post-command buttons.
/// `submodules`: `.gitmodules` exists.
pub fn reset_job(workdir: &Path, kind: ResetType, rev: &str, submodules: bool) -> ProgressJob {
    let launch = |c: &str| Invocation::new(c).with_paths([workdir.to_owned()]);
    let mut post = vec![PostAction::rerun("Retry", When::Failure)];
    if kind == ResetType::Hard {
        post.push(PostAction::on_success("Clean up", launch("cleanup")));
        if submodules {
            post.push(PostAction::on_success(
                "Update submodules",
                launch("subupdate").with("bkpath", workdir.to_string_lossy().into_owned()),
            ));
        }
    }
    for verb in ["good", "bad", "skip", "reset"] {
        post.push(PostAction::launch(
            &format!("Bisect {verb}"),
            When::SuccessIf(Check::Bisecting),
            launch("bisect").with_switch(verb),
        ));
    }
    ProgressJob {
        prepare: None,
        title: crate::window_title(workdir, "Reset"),
        git: Git::new(workdir),
        commands: vec![commands::reset(kind, rev)],
        post_actions: post,
        close_on_end: crate::progress::default_close_on_end(),
        end: EndRules::default(),
    }
}

/// Opens the Reset dialog for `rev`. `on_done(success)` runs after git finished.
pub fn show(
    workdir: PathBuf,
    rev: &str,
    on_done: impl Fn(bool) + 'static,
) -> Result<(), slint::PlatformError> {
    show_inner(workdir, rev, None, on_done)
}

/// [`show`] with `kind` selected (`CAppUtils::GitReset(rev, type)`).
pub fn show_with_type(
    workdir: PathBuf,
    rev: &str,
    kind: ResetType,
    on_done: impl Fn(bool) + 'static,
) -> Result<(), slint::PlatformError> {
    show_inner(workdir, rev, Some(kind), on_done)
}

fn type_index(kind: ResetType) -> i32 {
    match kind {
        ResetType::Soft => 0,
        ResetType::Hard => 2,
        _ => 1,
    }
}

fn show_inner(
    workdir: PathBuf,
    rev: &str,
    kind: Option<ResetType>,
    on_done: impl Fn(bool) + 'static,
) -> Result<(), slint::PlatformError> {
    let dlg = ResetDialog::new()?;
    if let Some(kind) = kind {
        dlg.set_reset_type(type_index(kind));
    }
    let repo = Repo::discover(&workdir).ok();
    let branch = repo
        .as_ref()
        .and_then(|r| r.current_branch().ok().flatten())
        .unwrap_or_else(|| "(no branch)".to_owned());
    dlg.set_dialog_title(crate::window_title(&workdir, "Reset").into());
    dlg.set_current_branch(branch.into());
    let versions = versions(repo.as_ref());
    dlg.set_branches(string_model(&versions.branches));
    dlg.set_tags(string_model(&versions.tags));
    let (mode, b, t) = versions.locate(rev);
    dlg.set_version_mode(mode);
    dlg.set_branch_index(b);
    dlg.set_tag_index(t);
    dlg.set_revision(if mode == 3 { rev } else { "" }.into());
    let on_done = std::rc::Rc::new(on_done);
    {
        let weak = dlg.as_weak();
        dlg.on_cancel(move || {
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
    }
    {
        let workdir = workdir.clone();
        dlg.on_show_modified(move || {
            spawn_launcher(&Invocation::new("repostatus").with_paths([workdir.clone()]));
        });
    }
    {
        let weak = dlg.as_weak();
        dlg.on_ok(move || {
            let Some(d) = weak.upgrade() else { return };
            let rev = versions.selected(
                d.get_version_mode(),
                d.get_branch_index(),
                d.get_tag_index(),
                d.get_revision().as_str(),
            );
            let valid = Git::new(&workdir)
                .output([
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{rev}^{{commit}}"),
                ])
                .is_ok_and(|o| o.success());
            if rev.trim().is_empty() || !valid {
                d.set_error_text(format!("\"{rev}\" is not a valid revision.").into());
                return;
            }
            let kind = reset_type(d.get_reset_type());
            let job = reset_job(&workdir, kind, &rev, workdir.join(".gitmodules").exists());
            let _ = d.hide();
            let on_done = on_done.clone();
            match crate::progress::start(job, move |ok| on_done(ok)) {
                Ok(p) => keep_alive(p),
                Err(e) => eprintln!("reset: {e}"),
            }
        });
    }
    crate::window::prepare(&dlg);
    dlg.show()?;
    keep_alive(dlg);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::{Facts, shows};

    fn shown(job: &ProgressJob, ok: bool, facts: &Facts) -> Vec<String> {
        job.post_actions
            .iter()
            .filter(|a| shows(&a.when, ok, "", facts))
            .map(|a| a.label.clone())
            .collect()
    }

    #[test]
    fn reset_buttons() {
        let w = Path::new("/w");
        let bisecting = Facts::of([(Check::Bisecting, true)]);
        let none = Facts::default();
        for kind in [ResetType::Soft, ResetType::Mixed, ResetType::Hard] {
            for submodules in [false, true] {
                let job = reset_job(w, kind, "HEAD~1", submodules);
                assert_eq!(shown(&job, false, &bisecting), ["Retry"]);
                assert!(job.post_actions[0].rerun);
                let mut expected: Vec<&str> = Vec::new();
                if kind == ResetType::Hard {
                    expected.push("Clean up");
                    if submodules {
                        expected.push("Update submodules");
                    }
                }
                assert_eq!(shown(&job, true, &none), expected);
                expected.extend(["Bisect good", "Bisect bad", "Bisect skip", "Bisect reset"]);
                assert_eq!(shown(&job, true, &bisecting), expected);
                assert_eq!(job.commands, [commands::reset(kind, "HEAD~1")]);
            }
        }
        let job = reset_job(w, ResetType::Mixed, "HEAD", false);
        let bad = job
            .post_actions
            .iter()
            .find(|a| a.label == "Bisect bad")
            .unwrap();
        assert_eq!(bad.invocation.command, "bisect");
        assert!(bad.invocation.has("bad") && !bad.invocation.has("good"));
        assert_eq!(bad.invocation.paths().unwrap(), [PathBuf::from("/w")]);
    }
}
