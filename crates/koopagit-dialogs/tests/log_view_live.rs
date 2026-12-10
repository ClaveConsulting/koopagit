//! The Log's View menu: Hide/Gray Unrelated Changed Paths and Show
//! Unversioned Files act on the changed-files list, and Gravatar fetches
//! nothing while unchecked (one test per binary: the
//! testing backend's event loop can be set up once per process).

mod common;

use std::path::PathBuf;

use common::*;
use koopagit_core::git_cli::Git;
use koopagit_core::launcher::Invocation;
use koopagit_core::settings::Settings;
use koopagit_dialogs::{LogDialog, log};
use slint::{ComponentHandle, Model};

/// The listed files with their colour class.
fn files(d: &LogDialog) -> Vec<(String, i32)> {
    let f = d.get_files();
    (0..f.row_count())
        .filter_map(|i| f.row_data(i))
        .map(|r| (r.path.to_string(), r.kind))
        .collect()
}

fn open(wd: PathBuf, paths: Vec<PathBuf>) -> LogDialog {
    open_with(wd, paths, Settings::default())
}

fn open_with(wd: PathBuf, paths: Vec<PathBuf>, settings: Settings) -> LogDialog {
    let dlg = log::open_for_test_with(wd, paths, Invocation::new("log"), settings).unwrap();
    dlg.show().unwrap();
    let weak = dlg.as_weak();
    assert!(
        spin_until(move || weak
            .upgrade()
            .is_some_and(|d| !d.get_loading() && d.get_rows().row_count() >= 2)),
        "the Log loads"
    );
    dlg
}

/// Waits until the file list is `want`.
fn wait_files(d: &LogDialog, want: &[(&str, i32)]) {
    let want: Vec<(String, i32)> = want.iter().map(|(p, k)| (p.to_string(), *k)).collect();
    let weak = d.as_weak();
    let w = want.clone();
    assert!(
        spin_until(move || weak.upgrade().is_some_and(|d| files(&d) == w)),
        "files {:?}, want {want:?}",
        files(d)
    );
}

/// The row whose message is `msg`.
fn row_of(d: &LogDialog, msg: &str) -> i32 {
    let rows = d.get_rows();
    (0..rows.row_count())
        .find(|&i| rows.row_data(i).is_some_and(|r| r.message == msg))
        .unwrap() as i32
}

#[test]
fn unrelated_paths_and_unversioned_files() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let dir = tempfile::tempdir().unwrap();
    let wd = dir.path().to_owned();
    let git = Git::new(&wd);
    git.run(["init", "-q", "-b", "main"]).unwrap();
    git.run(["config", "user.name", "T"]).unwrap();
    git.run(["config", "user.email", "t@example.com"]).unwrap();
    std::fs::create_dir(wd.join("docs")).unwrap();
    std::fs::write(wd.join("docs/a.md"), "1\n").unwrap();
    std::fs::write(wd.join("top.txt"), "1\n").unwrap();
    git.run(["add", "-A"]).unwrap();
    git.run(["commit", "-q", "-m", "first"]).unwrap();
    std::fs::write(wd.join("docs/a.md"), "2\n").unwrap();
    std::fs::write(wd.join("top.txt"), "2\n").unwrap();
    git.run(["add", "-A"]).unwrap();
    git.run(["commit", "-q", "-m", "both"]).unwrap();
    std::fs::write(wd.join("top.txt"), "3\n").unwrap();
    std::fs::write(wd.join("new.txt"), "untracked\n").unwrap();

    // A Log for the folder `docs`: Gray when it opens.
    let d = open(wd.clone(), vec![wd.join("docs")]);
    assert!(d.get_gray_unrelated() && !d.get_hide_unrelated());
    d.invoke_row_pressed(row_of(&d, "both"), false, false);
    wait_files(&d, &[("docs/a.md", 3), ("top.txt", 7)]);
    // Hide.
    d.set_hide_unrelated(true);
    d.set_gray_unrelated(false);
    d.invoke_view_files_changed();
    wait_files(&d, &[("docs/a.md", 3)]);
    // Off.
    d.set_hide_unrelated(false);
    d.invoke_view_files_changed();
    wait_files(&d, &[("docs/a.md", 3), ("top.txt", 3)]);
    // Gray with "Show Whole Project" checked: nothing is grayed.
    d.set_gray_unrelated(true);
    d.set_whole_project(true);
    d.invoke_view_files_changed();
    settle_for(200);
    wait_files(&d, &[("docs/a.md", 3), ("top.txt", 3)]);
    d.set_whole_project(false);
    d.invoke_view_files_changed();
    wait_files(&d, &[("docs/a.md", 3), ("top.txt", 7)]);
    // A header sort keeps the unrelated path gray (Path, twice: descending).
    let bridge = d.global::<koopagit_dialogs::FileListBridge>();
    bridge.invoke_header_clicked(1, 0);
    bridge.invoke_header_clicked(1, 0);
    wait_files(&d, &[("top.txt", 7), ("docs/a.md", 3)]);
    d.hide().unwrap();
    drop(d);

    // The working-tree row: the untracked file only while Show Unversioned
    // Files is checked (AddBeforeCommit, default on).
    let d = open(wd.clone(), Vec::new());
    assert!(d.get_show_unversioned());
    d.invoke_row_pressed(0, false, false);
    wait_files(&d, &[("new.txt", 6), ("top.txt", 3)]);
    d.set_show_unversioned(false);
    d.invoke_view_files_changed();
    wait_files(&d, &[("top.txt", 3)]);
    d.hide().unwrap();
    drop(d);

    // Gravatar is unchecked by default: selecting a commit fetches nothing.
    // The address is a closed local port, so a request never leaves the
    // machine.
    let requests =
        || koopagit_dialogs::gravatar::REQUESTS.load(std::sync::atomic::Ordering::SeqCst);
    let mut s = Settings::default();
    s.set("GravatarUrl", "http://127.0.0.1:9/%HASH%");
    let d = open_with(wd.clone(), Vec::new(), s);
    assert!(!d.get_show_gravatar());
    d.invoke_row_pressed(row_of(&d, "both"), false, false);
    wait_files(&d, &[("docs/a.md", 3), ("top.txt", 3)]);
    settle_for(800);
    assert_eq!(requests(), 0);
    // Checked: the selected commit's picture is asked for; the failed
    // download leaves the box blank.
    d.set_show_gravatar(true);
    d.invoke_gravatar_toggled();
    assert!(spin_until(move || requests() == 1));
    settle_for(300);
    assert_eq!(d.get_gravatar().size().width, 0);
    d.hide().unwrap();
}
