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
use slint::{ComponentHandle, Model};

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
    add_reports_each_file(tmp.path());
}

fn add_reports_each_file(tmp: &Path) {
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
    dlg.hide().unwrap();
}
