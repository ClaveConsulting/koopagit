//! The Log's Walk Behavior menu and three-state "All Branches" box: Follow
//! renames is only for a file, turning it on leaves the all-branch modes,
//! the box's click rule and its saved value, and the labeled-commits filter
//! (one test per binary: the testing backend's event loop can be set up once
//! per process).

mod common;

use std::path::Path;

use common::*;
use koopagit_core::Repo;
use koopagit_core::git_cli::Git;
use koopagit_core::launcher::Invocation;
use koopagit_core::settings::{Settings, workdir_key};
use koopagit_dialogs::{LogDialog, log};
use slint::{ComponentHandle, Model};

fn commit(git: &Git, msg: &str) {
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

/// The enabled flag of the ref label menu's entry `title`.
fn ref_menu_enabled(d: &LogDialog, title: &str) -> bool {
    d.invoke_ref_menu_opening();
    let blocks = d.invoke_ref_menu();
    let items = blocks.row_data(0).unwrap().items;
    (0..items.row_count())
        .filter_map(|i| items.row_data(i))
        .find(|l| l.title == title)
        .unwrap_or_else(|| panic!("no ref menu entry {title}"))
        .enabled
}

fn open(workdir: &Path, path: &Path, settings: &Path) -> LogDialog {
    let dlg = log::open_for_test_with(
        workdir.to_owned(),
        vec![path.to_owned()],
        Invocation::new("log"),
        Settings::load(settings).unwrap(),
    )
    .unwrap();
    dlg.show().unwrap();
    dlg
}

#[test]
fn walk_behavior_and_all_branches() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let dir = tempfile::tempdir().unwrap();
    let wd = dir.path().to_owned();
    let git = Git::new(&wd);
    git.run(["init", "-q", "-b", "main"]).unwrap();
    git.run(["config", "user.name", "T"]).unwrap();
    git.run(["config", "user.email", "t@example.com"]).unwrap();
    std::fs::write(wd.join("a.txt"), "one\ntwo\nthree\nfour\nfive\n").unwrap();
    commit(&git, "add");
    git.run(["tag", "v1"]).unwrap();
    git.run(["mv", "a.txt", "b.txt"]).unwrap();
    commit(&git, "rename");
    std::fs::write(wd.join("b.txt"), "one\ntwo\nthree\nfour\nfive\nsix\n").unwrap();
    commit(&git, "change");
    git.run(["branch", "side"]).unwrap();

    let cfg = tempfile::tempdir().unwrap();
    let settings_path = cfg.path().join("settings.ini");
    let key = workdir_key(Repo::discover(&wd).unwrap().workdir());
    let all_key = format!(r"LogDialog\AllBranch\{key}");
    let saved_all = || Settings::load(&settings_path).unwrap().dword(&all_key, 99);
    {
        let mut s = Settings::load(&settings_path).unwrap();
        s.set(&all_key, 1u32);
        s.save().unwrap();
    }

    // A Log of the work tree: Follow renames is disabled.
    let dlg = open(&wd, &wd, &settings_path);
    assert!(!dlg.get_follow_enabled(), "directory Log");
    wait_for(&dlg, &["change", "rename", "add"], "directory Log");

    // "Show labeled commits only": HEAD and the tagged commit.
    dlg.set_labeled_only(true);
    dlg.invoke_refresh();
    wait_for(&dlg, &["change", "add"], "labeled commits only");
    // Hiding tags reloads: only HEAD is left.
    dlg.set_show_tags(false);
    dlg.invoke_labels_changed();
    wait_for(&dlg, &["change"], "labeled commits without tags");
    // Compressed Graph replaces it.
    dlg.set_show_tags(true);
    dlg.set_compressed_graph(true);
    dlg.set_labeled_only(false);
    assert_eq!(dlg.get_show_filter(), 1);
    dlg.invoke_refresh();
    wait_for(&dlg, &["change", "add"], "compressed graph");
    drop(dlg);

    // A Log of one file, opened with every branch shown.
    let dlg = open(&wd, &wd.join("b.txt"), &settings_path);
    assert!(dlg.get_follow_enabled(), "file Log");
    assert_eq!(dlg.get_all_branches_state(), 1);
    assert!(dlg.get_all_branches_enabled());
    wait_for(&dlg, &["change", "rename"], "file Log");
    assert!(ref_menu_enabled(&dlg, "All"));

    // Follow renames: back to HEAD, the box unchecked and disabled, the
    // older name's commit listed and no graph.
    dlg.set_follow_renames(true);
    dlg.invoke_follow_renames_toggled();
    assert_eq!(dlg.get_all_branches_state(), 0);
    assert!(!dlg.get_all_branches_enabled());
    assert_eq!(dlg.get_ref_label(), "main");
    for entry in ["All", "All basic refs", "All local branches"] {
        assert!(!ref_menu_enabled(&dlg, entry), "{entry} while following");
    }
    wait_for(&dlg, &["change", "rename", "add"], "following");
    assert_eq!(dlg.get_graph_width(), 0.0);
    // A click on the disabled box does nothing.
    dlg.invoke_toggle_all_branches();
    assert_eq!(dlg.get_all_branches_state(), 0);

    dlg.set_follow_renames(false);
    dlg.invoke_follow_renames_toggled();
    assert!(dlg.get_all_branches_enabled());
    assert_eq!(dlg.get_all_branches_state(), 0);
    wait_for(&dlg, &["change", "rename"], "not following");

    // Local branches and basic refs show the middle state; a click clears it
    // and saves at once.
    for id in [6, 5] {
        dlg.invoke_ref_menu_action(id);
        assert_eq!(dlg.get_all_branches_state(), 2, "ref menu entry {id}");
        dlg.invoke_toggle_all_branches();
        assert_eq!(dlg.get_all_branches_state(), 0, "click from {id}");
        assert_eq!(dlg.get_ref_label(), "main");
        assert_eq!(saved_all(), 0, "saved after the click from {id}");
    }
    // A click on the unchecked box shows every branch and saves it.
    dlg.invoke_toggle_all_branches();
    assert_eq!(dlg.get_all_branches_state(), 1);
    assert_eq!(dlg.get_ref_label(), "<All Branches>");
    assert_eq!(saved_all(), 1);
    wait_for(&dlg, &["change", "rename"], "all branches");
}
