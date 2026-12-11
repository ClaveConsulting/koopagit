//! Partial Staging in the Commit dialog on a real repository and a running
//! event loop (the testing backend allows one such test per binary).

mod common;

use common::*;
use koopagit_dialogs::*;
use slint::ComponentHandle;

/// With staging support on, "Partial Staging>>" shows the selected file's
/// index to working tree diff, and "Stage selected hunks" on a line of the
/// first hunk stages that hunk only: the row becomes partially staged.
#[test]
fn commit_staging_live() {
    use koopagit_core::git_cli::Git;
    use slint::Model;

    i_slint_backend_testing::init_integration_test_with_system_time();
    let dir = tempfile::tempdir().unwrap();
    let git = Git::new(dir.path());
    git.run(["init", "-q", "-b", "main"]).unwrap();
    for (k, v) in [
        ("user.name", "t"),
        ("user.email", "t@t"),
        ("core.autocrlf", "false"),
    ] {
        git.run(["config", k, v]).unwrap();
    }
    let original: String = (1..=30).map(|i| format!("line {i}\n")).collect();
    std::fs::write(dir.path().join("a.txt"), &original).unwrap();
    git.run(["add", "-A"]).unwrap();
    git.run(["commit", "-qm", "first"]).unwrap();
    // Two changes far apart: two hunks.
    let changed = original
        .replace("line 2\n", "line two\n")
        .replace("line 28\n", "line twenty-eight\n");
    std::fs::write(dir.path().join("a.txt"), &changed).unwrap();
    git.run(["config", "tgit.commitstagingsupport", "true"])
        .unwrap();

    let dlg = koopagit_dialogs::commit::open_for_test(dir.path().to_owned()).unwrap();
    assert!(dlg.get_staging_support(), "the mode starts from git config");
    dlg.show().unwrap();
    // The row loads not staged.
    let weak = dlg.as_weak();
    assert!(spin_until(move || {
        weak.upgrade().is_some_and(|d| {
            !d.get_loading()
                && d.get_rows().row_count() == 1
                && !d.get_rows().row_data(0).unwrap().checked
        })
    }));
    // Select the row and open "Partial Staging>>".
    dlg.invoke_focus_list();
    press(dlg.window(), K::DownArrow);
    dlg.invoke_partial_staging(1);
    assert!(dlg.get_patch_visible());
    assert_eq!(dlg.get_patch_mode(), 1);
    let lines = |d: &CommitDialog| -> Vec<String> {
        d.global::<PatchPane>()
            .get_lines()
            .iter()
            .map(|l| l.text.to_string())
            .collect()
    };
    let weak = dlg.as_weak();
    assert!(
        spin_until(move || {
            weak.upgrade().is_some_and(|d| {
                lines(&d).iter().filter(|l| l.starts_with("@@ ")).count() == 2
                    && d.global::<PatchPane>().get_staging_enabled()
            })
        }),
        "the staging diff shows: {:?}",
        lines(&dlg)
    );
    // Select a line of the first hunk and stage its hunk.
    let first_added = lines(&dlg).iter().position(|l| l == "+line two").unwrap();
    let g = dlg.global::<PatchPane>();
    g.set_sel_anchor(first_added as i32);
    g.set_sel_end(first_added as i32);
    assert!(g.get_can_stage());
    g.invoke_stage(true);

    let weak = dlg.as_weak();
    let g2 = git.clone();
    assert!(
        spin_until(move || {
            weak.upgrade().is_some_and(|d| {
                let row = d.get_rows().row_data(0).unwrap();
                row.partial && row.checked && !d.get_staging_busy()
            }) && g2
                .run(["diff", "--cached"])
                .is_ok_and(|t| t.matches("\n@@ ").count() == 1 && t.contains("+line two"))
        }),
        "the first hunk is staged: {:?}",
        git.run(["diff", "--cached"])
    );
    let unstaged = git.run(["diff"]).unwrap();
    assert!(unstaged.contains("+line twenty-eight"), "{unstaged}");
    assert!(!unstaged.contains("+line two\n"), "{unstaged}");
    // The pane shows the rest: one hunk left to stage.
    let weak = dlg.as_weak();
    assert!(
        spin_until(move || {
            weak.upgrade().is_some_and(|d| {
                let l = lines(&d);
                l.iter().filter(|l| l.starts_with("@@ ")).count() == 1
                    && l.iter().any(|l| l == "+line twenty-eight")
            })
        }),
        "the pane shows the new patch: {:?}",
        lines(&dlg)
    );
}
