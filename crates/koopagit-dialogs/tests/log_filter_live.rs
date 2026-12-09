//! The Log filter on its worker: an edited note is matched by its new text
//! after a reload, and typing waits for a pause (one test per binary: the
//! testing backend's event loop can be set up once per process).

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

/// The messages of the shown rows that are not the working-tree row.
fn commits(d: &LogDialog) -> Vec<String> {
    let rows = d.get_rows();
    (0..rows.row_count())
        .filter_map(|i| rows.row_data(i))
        .filter(|r| !r.wc)
        .map(|r| r.message.to_string())
        .collect()
}

/// Waits until the Log shows exactly the commits `want`.
fn wait_for(dlg: &LogDialog, want: &[&str], what: &str) {
    let weak = dlg.as_weak();
    let want_owned: Vec<String> = want.iter().map(|s| s.to_string()).collect();
    let held = spin_until(move || {
        weak.upgrade()
            .is_some_and(|d| !d.get_loading() && commits(&d) == want_owned)
    });
    assert!(held, "{what}: shows {want:?}, got {:?}", commits(dlg));
}

#[test]
fn filter_follows_reloads_and_waits_for_typing() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let dir = tempfile::tempdir().unwrap();
    let git = Git::new(dir.path());
    git.run(["init", "-q", "-b", "main"]).unwrap();
    git.run(["config", "user.name", "T"]).unwrap();
    git.run(["config", "user.email", "t@example.com"]).unwrap();
    commit(&git, "a.txt", "1\n", "first");
    commit(&git, "a.txt", "2\n", "second");
    commit(&git, "a.txt", "3\n", "third");
    git.run(["notes", "add", "-m", "old note", "HEAD~1"])
        .unwrap();

    let dlg = log::open_for_test(dir.path().to_owned()).unwrap();
    dlg.show().unwrap();
    wait_for(&dlg, &["third", "second", "first"], "loaded");

    // Notes ticked, Enter: the commit with the note.
    dlg.set_filter_notes(true);
    dlg.set_filter_text("old note".into());
    dlg.invoke_filter_changed();
    wait_for(&dlg, &["second"], "old note");

    // The note changes; after a reload its old text matches nothing.
    git.run(["notes", "add", "-f", "-m", "new note", "HEAD~1"])
        .unwrap();
    dlg.invoke_refresh();
    assert!(dlg.get_loading());
    wait_for(&dlg, &[], "old note after the reload");
    dlg.set_filter_text("new note".into());
    dlg.invoke_filter_changed();
    wait_for(&dlg, &["second"], "new note");

    // Typing waits for a pause before the list is filtered.
    dlg.set_filter_text("first".into());
    dlg.invoke_filter_edited();
    assert_eq!(commits(&dlg), ["second"], "right after typing");
    settle_for(300);
    assert_eq!(commits(&dlg), ["second"], "during the pause");
    settle_for(1000);
    assert_eq!(commits(&dlg), ["first"], "after the pause");

    // Clearing the text filters at once.
    dlg.set_filter_text("".into());
    dlg.invoke_filter_edited();
    assert_eq!(commits(&dlg), ["third", "second", "first"], "cleared");
}
