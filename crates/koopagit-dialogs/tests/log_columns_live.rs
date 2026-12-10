//! The Log's revision-list columns: the default set, the chooser, moving,
//! resizing and hiding, the saved `StatusColumns\logloglist*` values, Reset
//! columns, the Bug-ID column, and the Actions marks loading in the
//! background (one test per binary: the testing backend's event loop can be
//! set up once per process).

mod common;

use std::path::Path;

use common::*;
use koopagit_core::git_cli::Git;
use koopagit_core::launcher::Invocation;
use koopagit_core::settings::Settings;
use koopagit_dialogs::{LogDialog, log};
use slint::{ComponentHandle, Model};

fn commit(git: &Git, msg: &str) {
    git.run(["add", "-A"]).unwrap();
    git.run(["commit", "-q", "-m", msg]).unwrap();
}

/// The shown columns' ids.
fn column_ids(d: &LogDialog) -> Vec<i32> {
    d.get_columns().iter().map(|c| c.id).collect()
}

/// The chooser's column ids.
fn choice_ids(d: &LogDialog) -> Vec<i32> {
    d.get_column_choices().iter().map(|c| c.id).collect()
}

fn open(workdir: &Path, settings: &Path) -> (LogDialog, log::Finish) {
    let (dlg, finish) = log::open_for_test_finish(
        workdir.to_owned(),
        Vec::new(),
        Invocation::new("log"),
        Settings::load(settings).unwrap(),
    )
    .unwrap();
    dlg.show().unwrap();
    let weak = dlg.as_weak();
    assert!(
        spin_until(move || weak
            .upgrade()
            .is_some_and(|d| !d.get_loading() && d.get_rows().row_count() >= 4)),
        "the Log loads"
    );
    (dlg, finish)
}

/// The Actions cells of every row, asking the model for each row.
fn actions(d: &LogDialog) -> Vec<i32> {
    let rows = d.get_rows();
    (0..rows.row_count())
        .filter_map(|i| rows.row_data(i))
        .map(|r| r.actions)
        .collect()
}

#[test]
fn columns_chooser_saved_state_and_actions() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let dir = tempfile::tempdir().unwrap();
    let wd = dir.path().to_owned();
    let git = Git::new(&wd);
    git.run(["init", "-q", "-b", "main"]).unwrap();
    git.run(["config", "user.name", "T"]).unwrap();
    git.run(["config", "user.email", "t@example.com"]).unwrap();
    std::fs::write(wd.join("a.txt"), "one\n").unwrap();
    commit(&git, "add");
    std::fs::write(wd.join("a.txt"), "two\n").unwrap();
    commit(&git, "change");
    std::fs::remove_file(wd.join("a.txt")).unwrap();
    commit(&git, "Fix #12: delete");
    std::fs::write(wd.join("b.txt"), "new\n").unwrap();
    git.run(["add", "b.txt"]).unwrap();

    let cfg = tempfile::tempdir().unwrap();
    let settings_path = cfg.path().join("settings.ini");
    let (dlg, finish) = open(&wd, &settings_path);

    // Upstream's default set; no Bug-ID without bugtraq.
    assert_eq!(column_ids(&dlg), [0, 4, 5, 6, 7]);
    assert_eq!(choice_ids(&dlg), [3, 4, 5, 6, 7, 8, 9, 10, 11]);

    // The Actions marks load for the drawn rows, without a selection.
    let first = actions(&dlg);
    assert!(first.contains(&-1), "loading first: {first:?}");
    let weak = dlg.as_weak();
    assert!(
        spin_until(move || weak
            .upgrade()
            .is_some_and(|d| actions(&d).iter().all(|&a| a >= 0))),
        "marks arrive: {:?}",
        actions(&dlg)
    );
    // The working-tree row (an added file), then delete, change, add.
    assert_eq!(actions(&dlg), [2, 4, 1, 2]);

    // Hide Author, move Date before Message, resize Date.
    dlg.invoke_column_chosen(6, false);
    assert_eq!(column_ids(&dlg), [0, 4, 5, 7]);
    dlg.invoke_column_moved(3, 2);
    assert_eq!(column_ids(&dlg), [0, 4, 7, 5]);
    dlg.invoke_column_resized(2, 200.0);
    assert_eq!(dlg.get_columns().row_data(2).unwrap().width, 200.0);
    // Nothing is written before the Log closes.
    assert!(
        Settings::load(&settings_path)
            .unwrap()
            .get(r"StatusColumns\logloglist")
            .is_none()
    );
    finish(&dlg);
    drop(dlg);
    let saved = Settings::load(&settings_path).unwrap();
    assert_eq!(saved.get(r"StatusColumns\Version"), Some("6"));
    assert_eq!(saved.get(r"StatusColumns\logloglistVersion"), Some("6"));
    assert_eq!(saved.get(r"StatusColumns\logloglist"), Some("12465"));
    assert_eq!(
        saved.get(r"StatusColumns\logloglist_Order"),
        Some("000102030407050608090A0B0C0D")
    );
    let widths = saved.get(r"StatusColumns\logloglist_Width").unwrap();
    assert_eq!(&widths[7 * 8..8 * 8], "000000C8");
    assert_eq!(&widths[..8], "7FFFFFFF");

    // A new Log shows the same columns; with bugtraq, Bug-ID too.
    git.run(["config", "bugtraq.logregex", r"#(\d+)"]).unwrap();
    let (dlg, _finish) = open(&wd, &settings_path);
    assert_eq!(column_ids(&dlg), [0, 4, 7, 5, 12]);
    assert_eq!(dlg.get_columns().row_data(2).unwrap().width, 200.0);
    assert!(choice_ids(&dlg).contains(&12));
    let bug = dlg.get_rows().row_data(1).unwrap();
    assert_eq!(bug.bug_id, "12");
    assert_eq!(bug.email, "", "Email is hidden");

    // A notice that replaces the question does not answer it: its OK
    // leaves the columns alone.
    dlg.invoke_reset_columns();
    dlg.set_jump_type(0);
    dlg.set_jump_text("no such author".into());
    dlg.invoke_jump(false);
    assert_eq!(dlg.get_notice_text(), "No matching revision found.");
    dlg.invoke_notice_clicked(0);
    assert_eq!(column_ids(&dlg), [0, 4, 7, 5, 12]);

    // Reset columns asks first; Yes gives the defaults.
    dlg.invoke_reset_columns();
    assert_eq!(dlg.get_notice_text(), "Are you sure to reset columns?");
    dlg.invoke_notice_clicked(1);
    assert_eq!(column_ids(&dlg), [0, 4, 7, 5, 12]);
    dlg.invoke_reset_columns();
    dlg.invoke_notice_clicked(0);
    assert_eq!(column_ids(&dlg), [0, 4, 5, 6, 7, 12]);
    assert_eq!(dlg.get_notice_text(), "");
    drop(dlg);

    // A refresh before the first load lands drops that load's result; the
    // newer load still reads `bugtraq.*`, so Bug-ID becomes available.
    let (dlg, _finish) = log::open_for_test_finish(
        wd.clone(),
        Vec::new(),
        Invocation::new("log"),
        Settings::load(&settings_path).unwrap(),
    )
    .unwrap();
    dlg.show().unwrap();
    dlg.invoke_refresh();
    let weak = dlg.as_weak();
    assert!(
        spin_until(move || weak
            .upgrade()
            .is_some_and(|d| !d.get_loading() && d.get_rows().row_count() >= 4)),
        "the Log loads"
    );
    assert!(choice_ids(&dlg).contains(&12), "{:?}", choice_ids(&dlg));
}
