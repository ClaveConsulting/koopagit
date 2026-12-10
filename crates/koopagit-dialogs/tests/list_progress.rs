//! The Action/Path list window runs a job and reports one row per path (#84).

mod common;

use std::cell::Cell;
use std::path::Path;
use std::process::Command;
use std::rc::Rc;

use common::*;
use koopagit_core::fileops;
use koopagit_core::git_cli::Git;
use koopagit_core::launcher::CloseOnEnd;
use koopagit_dialogs::listprogress::{self, ListJob, RowAction};
use slint::Model;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn rows(dlg: &koopagit_dialogs::ListProgressDialog) -> Vec<(String, String)> {
    let m = dlg.get_rows();
    (0..m.row_count())
        .filter_map(|i| m.row_data(i))
        .map(|r| (r.action.to_string(), r.path.to_string()))
        .collect()
}

fn run(job: ListJob) -> (koopagit_dialogs::ListProgressDialog, bool) {
    let done = Rc::new(Cell::new(None::<bool>));
    let d = done.clone();
    let dlg = listprogress::start(job, move |ok| d.set(Some(ok))).unwrap();
    let d = done.clone();
    assert!(spin_until(move || d.get().is_some()));
    // The window update is queued after the callback.
    settle_for(50);
    (dlg, done.get().unwrap())
}

/// One test, so the event loop and the settings variable are set up once.
#[test]
fn list_window_reports_rows() {
    let tmp = tempfile::tempdir().unwrap();
    // SAFETY: the only test in this binary; set before any thread reads it.
    unsafe { std::env::set_var("KOOPAGIT_SETTINGS", tmp.path().join("settings.ini")) };
    i_slint_backend_testing::init_integration_test_with_system_time();
    // Each window stays open: hiding the last one would end the event loop.
    let _add = add_reports_each_file(tmp.path());
    let _resolve = resolve_skips_paths_that_are_not_unmerged(tmp.path());
    let _cancelled = ok_is_enabled_after_a_cancel(tmp.path());
}

/// A cancel sets `aborting`, which greys out the button. When the job ends,
/// the button turns into OK and must be clickable again.
fn ok_is_enabled_after_a_cancel(tmp: &Path) -> koopagit_dialogs::ListProgressDialog {
    let repo = tmp.join("cancel");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "a").unwrap();
    let job = ListJob {
        name: "Add",
        title_path: repo.clone(),
        git: Git::new(&repo),
        command_row: true,
        action: RowAction::Added,
        skipped: Vec::new(),
        steps: fileops::add_steps(&["a.txt".to_owned()]),
        info_on_success: "",
        post_actions: Vec::new(),
        close_on_end: CloseOnEnd::Manual,
    };
    let done = Rc::new(Cell::new(None::<bool>));
    let d = done.clone();
    let dlg = listprogress::start(job, move |ok| d.set(Some(ok))).unwrap();
    // The end of the job is queued on this thread, so it runs after this.
    dlg.set_aborting(true);
    let d = done.clone();
    assert!(spin_until(move || d.get().is_some()));
    settle_for(50);
    assert!(!dlg.get_running());
    assert!(!dlg.get_aborting(), "the OK button stays disabled");
    dlg
}

fn add_reports_each_file(tmp: &Path) -> koopagit_dialogs::ListProgressDialog {
    let repo = tmp.join("add");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "a").unwrap();
    std::fs::write(repo.join("b.txt"), "b").unwrap();
    let paths = vec!["a.txt".to_owned(), "b.txt".to_owned()];
    let job = ListJob {
        name: "Add",
        title_path: repo.clone(),
        git: Git::new(&repo),
        command_row: true,
        action: RowAction::Added,
        skipped: Vec::new(),
        steps: fileops::add_steps(&paths),
        info_on_success: "",
        post_actions: Vec::new(),
        close_on_end: CloseOnEnd::Manual,
    };
    let (dlg, ok) = run(job);
    assert!(ok);
    let got = rows(&dlg);
    assert_eq!(
        got[..3],
        [
            ("Command".to_owned(), "Add".to_owned()),
            ("Added".to_owned(), "a.txt".to_owned()),
            ("Added".to_owned(), "b.txt".to_owned()),
        ]
    );
    assert_eq!(got.len(), 4);
    assert_eq!(got[3].0, "Finished!");
    assert!(got[3].1.starts_with("Success ("), "{}", got[3].1);
    assert!(dlg.get_dialog_title().ends_with("Add Finished! - KoopaGit"));
    assert!(!dlg.get_running());
    assert_eq!(
        git(&repo, &["status", "--porcelain"]),
        "A  a.txt\nA  b.txt\n"
    );
    dlg
}

fn resolve_skips_paths_that_are_not_unmerged(tmp: &Path) -> koopagit_dialogs::ListProgressDialog {
    let repo = tmp.join("resolve");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "base\n").unwrap();
    std::fs::write(repo.join("c.txt"), "clean\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "base"]);
    git(&repo, &["checkout", "-qb", "other"]);
    std::fs::write(repo.join("a.txt"), "other\n").unwrap();
    git(&repo, &["commit", "-qam", "other"]);
    git(&repo, &["checkout", "-q", "main"]);
    std::fs::write(repo.join("a.txt"), "main\n").unwrap();
    git(&repo, &["commit", "-qam", "main"]);
    git(&repo, &["merge", "other"]);
    let unmerged: Vec<String> = git(&repo, &["diff", "--name-only", "--diff-filter=U"])
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(unmerged, ["a.txt"]);
    let requested = vec!["a.txt".to_owned(), "c.txt".to_owned()];
    let (paths, skipped) = koopagit_dialogs::fileops::split_resolve(&requested, &unmerged);
    let job = ListJob {
        name: "Resolve",
        title_path: repo.clone(),
        git: Git::new(&repo),
        command_row: false,
        action: RowAction::Resolved,
        skipped,
        steps: fileops::resolve_steps(&paths),
        info_on_success: "You need commit your change after resolve conflict",
        post_actions: Vec::new(),
        close_on_end: CloseOnEnd::Manual,
    };
    let (dlg, ok) = run(job);
    assert!(ok);
    let got = rows(&dlg);
    assert_eq!(
        got[..2],
        [
            ("Skipped".to_owned(), "c.txt".to_owned()),
            ("Resolved".to_owned(), "a.txt".to_owned()),
        ]
    );
    assert_eq!(got[2].0, "Finished!");
    assert_eq!(
        dlg.get_info_text(),
        "You need commit your change after resolve conflict"
    );
    assert!(
        dlg.get_dialog_title()
            .ends_with("Resolve Finished! - KoopaGit")
    );
    assert_eq!(git(&repo, &["diff", "--name-only", "--diff-filter=U"]), "");
    dlg
}
