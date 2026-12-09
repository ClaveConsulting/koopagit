//! Compare Revisions' "Revert to revision" on many files runs in the
//! background and reloads the list, on a running event loop (the testing
//! backend allows one such test per binary).

mod common;

use common::*;
use koopagit_core::git_cli::Git;
use koopagit_dialogs::{FileListBridge, filediff};
use slint::{ComponentHandle, Model};

/// `FileDiffAction::Revert1`.
const REVERT1: i32 = 3;
/// `FileListBridge` key code for Ctrl+A.
const SELECT_ALL: i32 = 2;

#[test]
fn revert_to_version_1_runs_in_the_background_and_reloads() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let dir = tempfile::tempdir().unwrap();
    let git = Git::new(dir.path());
    git.run(["init", "-q", "-b", "main"]).unwrap();
    git.run(["config", "user.name", "T"]).unwrap();
    git.run(["config", "user.email", "t@example.com"]).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
    write("a.txt", "a1\n");
    write("b.txt", "b1\n");
    git.run(["add", "-A"]).unwrap();
    git.run(["commit", "-q", "-m", "one"]).unwrap();
    let c1 = git.run(["rev-parse", "HEAD"]).unwrap().trim().to_owned();
    // The working tree changes both files and adds a staged one.
    write("a.txt", "a2\n");
    write("b.txt", "b2\n");
    write("c.txt", "c\n");
    git.run(["add", "c.txt"]).unwrap();

    let dlg = filediff::open_for_test(dir.path().to_owned(), &c1, "").unwrap();
    dlg.show().unwrap();
    assert_eq!(dlg.get_rows().row_count(), 3);
    let bridge = dlg.global::<FileListBridge>();
    bridge.invoke_key(0, SELECT_ALL, false);
    bridge.invoke_chosen(0, 0, REVERT1);

    let weak = dlg.as_weak();
    assert!(
        spin_until(move || weak
            .upgrade()
            .is_some_and(|d| d.get_rows().row_count() == 0)),
        "the list reloads after the revert: {} rows",
        dlg.get_rows().row_count()
    );
    let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
    assert_eq!(read("a.txt"), "a1\n");
    assert_eq!(read("b.txt"), "b1\n");
    // Not in version 1: dropped from the index, kept on disk.
    assert_eq!(read("c.txt"), "c\n");
    assert!(git.run(["ls-files", "c.txt"]).unwrap().trim().is_empty());
}
