//! The Commit dialog's patch pane on a real repository and a running event
//! loop (the testing backend allows one such test per binary).

mod common;

use common::*;
use koopagit_dialogs::*;
use slint::ComponentHandle;

/// The Commit dialog's pane opens from `tgit.commitshowpatch` and shows the
/// selected file's patch, loaded in the background.
#[test]
fn commit_patch_live() {
    use koopagit_core::git_cli::Git;
    use slint::Model;

    i_slint_backend_testing::init_integration_test_with_system_time();
    let dir = tempfile::tempdir().unwrap();
    let git = Git::new(dir.path());
    git.run(["init", "-q", "-b", "main"]).unwrap();
    for (k, v) in [("user.name", "t"), ("user.email", "t@t")] {
        git.run(["config", k, v]).unwrap();
    }
    for n in ["a.txt", "b.txt"] {
        std::fs::write(dir.path().join(n), "one\n").unwrap();
    }
    git.run(["add", "-A"]).unwrap();
    git.run(["commit", "-qm", "first"]).unwrap();
    for n in ["a.txt", "b.txt"] {
        std::fs::write(dir.path().join(n), "two\n").unwrap();
    }
    git.run(["config", "tgit.commitshowpatch", "true"]).unwrap();

    let dlg = koopagit_dialogs::commit::open_for_test(dir.path().to_owned()).unwrap();
    assert!(
        dlg.get_patch_visible(),
        "the pane opens from the git config"
    );
    dlg.show().unwrap();
    let lines = |d: &CommitDialog| {
        d.global::<PatchPane>()
            .get_lines()
            .iter()
            .map(|l| l.text.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    };
    // Nothing is selected: the checked rows (both files) show.
    let weak = dlg.as_weak();
    assert!(
        spin_until(move || {
            weak.upgrade().is_some_and(|d| {
                let t = lines(&d);
                t.contains("diff --git a/a.txt") && t.contains("diff --git a/b.txt")
            })
        }),
        "the checked rows' patch shows: {}",
        lines(&dlg)
    );
    // Selecting the first row narrows the pane to that file.
    dlg.invoke_focus_list();
    press(dlg.window(), K::DownArrow);
    let weak = dlg.as_weak();
    assert!(
        spin_until(move || {
            weak.upgrade().is_some_and(|d| {
                let t = lines(&d);
                t.contains("diff --git a/a.txt") && !t.contains("b.txt")
            })
        }),
        "the selected row's patch shows: {}",
        lines(&dlg)
    );
    // Closing the pane writes the config.
    dlg.invoke_toggle_patch();
    assert!(!dlg.get_patch_visible());
    let g = git.clone();
    assert!(spin_until(move || {
        g.run(["config", "--bool", "--get", "tgit.commitshowpatch"])
            .is_ok_and(|v| v.trim() == "false")
    }));
}
