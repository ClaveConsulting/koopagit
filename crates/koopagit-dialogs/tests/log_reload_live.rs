//! Fast reloads of the Log: only the newest load reaches the list (one test
//! per binary: the testing backend's event loop can be set up once per
//! process).

mod common;

use common::*;
use koopagit_core::git_cli::Git;
use koopagit_dialogs::{LogDialog, log};
use slint::{ComponentHandle, Model};

fn commit(git: &Git, name: &str, text: &str, msg: &str) {
    std::fs::write(git.workdir().join(name), text).unwrap();
    git.run(["add", "-A"]).unwrap();
    git.run(["commit", "-q", "-m", msg]).unwrap();
}

fn rows(d: &LogDialog) -> usize {
    d.get_rows().row_count()
}

/// Waits until the Log is not loading, then checks it still holds after the
/// queued work has had time to land.
fn assert_settles_at(dlg: &LogDialog, want: usize, what: &str) {
    let weak = dlg.as_weak();
    assert!(
        spin_until(move || weak.upgrade().is_some_and(|d| !d.get_loading())),
        "{what}: loading ends"
    );
    assert_eq!(rows(dlg), want, "{what}: rows when loading ends");
    settle_for(150);
    assert!(!dlg.get_loading(), "{what}: still not loading");
    assert_eq!(rows(dlg), want, "{what}: rows after settling");
    assert!(dlg.get_all_branches(), "{what}: the checkbox");
}

#[test]
fn fast_reloads_end_with_the_newest_list() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let dir = tempfile::tempdir().unwrap();
    let git = Git::new(dir.path());
    git.run(["init", "-q", "-b", "main"]).unwrap();
    git.run(["config", "user.name", "T"]).unwrap();
    git.run(["config", "user.email", "t@example.com"]).unwrap();
    commit(&git, "a.txt", "1\n", "one");
    commit(&git, "a.txt", "2\n", "two");
    git.run(["checkout", "-q", "-b", "side", "HEAD~1"]).unwrap();
    commit(&git, "b.txt", "1\n", "side one");
    commit(&git, "b.txt", "2\n", "side two");
    commit(&git, "b.txt", "3\n", "side three");
    git.run(["checkout", "-q", "main"]).unwrap();

    let dlg = log::open_for_test(dir.path().to_owned()).unwrap();
    dlg.show().unwrap();
    let weak = dlg.as_weak();
    assert!(spin_until(move || weak
        .upgrade()
        .is_some_and(|d| !d.get_loading() && rows(&d) > 0)));
    // Working tree, two, one.
    let head_rows = rows(&dlg);
    assert_eq!(head_rows, 3);
    let all_rows = head_rows + 3;

    // On, off, on in quick succession, as the checkbox does it.
    for on in [true, false, true] {
        dlg.set_all_branches(on);
        dlg.invoke_refresh();
    }
    assert!(dlg.get_loading());
    assert_settles_at(&dlg, all_rows, "All Branches toggled");

    // F5 twice.
    press(dlg.window(), K::F5);
    press(dlg.window(), K::F5);
    assert_settles_at(&dlg, all_rows, "F5 twice");
}
