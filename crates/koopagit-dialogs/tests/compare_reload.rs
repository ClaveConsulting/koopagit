//! Compare Revisions keeps its file list bound to the dialog after an invalid
//! revision, so a valid one shows the files again.

mod common;

use koopagit_core::git_cli::Git;
use koopagit_dialogs::filediff;
use slint::Model;

fn commit(git: &Git, files: &[(&str, &str)], msg: &str) -> String {
    for (name, text) in files {
        std::fs::write(git.workdir().join(name), text).unwrap();
    }
    git.run(["add", "-A"]).unwrap();
    git.run(["commit", "-q", "-m", msg]).unwrap();
    git.run(["rev-parse", "HEAD"]).unwrap().trim().to_owned()
}

#[test]
fn list_shows_files_again_after_an_invalid_revision() {
    common::init();
    let dir = tempfile::tempdir().unwrap();
    let git = Git::new(dir.path());
    git.run(["init", "-q", "-b", "main"]).unwrap();
    git.run(["config", "user.name", "T"]).unwrap();
    git.run(["config", "user.email", "t@example.com"]).unwrap();
    let c1 = commit(&git, &[("a.txt", "a1\n"), ("b.txt", "b1\n")], "one");
    let c2 = commit(&git, &[("a.txt", "a2\n"), ("b.txt", "b2\n")], "two");

    let dlg = filediff::open_for_test(dir.path().to_owned(), &c1, &c2).unwrap();
    assert_eq!(dlg.get_rows().row_count(), 2);

    dlg.set_rev1_text("foo".into());
    dlg.invoke_rev_entered();
    assert_eq!(dlg.get_list_text().as_str(), "\"foo\" is invalid.");
    assert_eq!(dlg.get_rows().row_count(), 0);

    dlg.set_rev1_text(c1.as_str().into());
    dlg.invoke_rev_entered();
    assert_eq!(dlg.get_list_text().as_str(), "");
    assert_eq!(
        dlg.get_rows().row_count(),
        2,
        "the dialog shows the reloaded files"
    );
}
