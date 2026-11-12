//! The Log's built-in diff and background selection loading, on a real
//! repository and a running event loop (one test per binary: the testing
//! backend's event loop can be set up once per process).

mod common;

use std::time::{Duration, Instant};

use common::*;
use koopagit_core::git_cli::Git;
use koopagit_dialogs::diffpane::side_text;
use koopagit_dialogs::{DiffPane, FileListBridge, LogDialog, log};
use slint::{ComponentHandle, Model};

/// Runs the event loop until `done` holds (or a few seconds pass).
fn spin_until(done: impl Fn() -> bool + 'static) -> bool {
    let start = Instant::now();
    let done = std::rc::Rc::new(done);
    let timer = slint::Timer::default();
    {
        let done = done.clone();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(5),
            move || {
                if done() || start.elapsed() > Duration::from_secs(10) {
                    let _ = slint::quit_event_loop();
                }
            },
        );
    }
    slint::run_event_loop().unwrap();
    done()
}

/// Lets queued work finish for a while.
fn settle(ms: u64) {
    slint::Timer::single_shot(Duration::from_millis(ms), || {
        let _ = slint::quit_event_loop();
    });
    slint::run_event_loop().unwrap();
}

fn commit(git: &Git, files: &[(&str, &str)], msg: &str) -> String {
    for (name, text) in files {
        std::fs::write(git.workdir().join(name), text).unwrap();
    }
    git.run(["add", "-A"]).unwrap();
    git.run(["commit", "-q", "-m", msg]).unwrap();
    git.run(["rev-parse", "HEAD"]).unwrap().trim().to_owned()
}

fn file_paths(d: &LogDialog) -> Vec<String> {
    let files = d.get_files();
    (0..files.row_count())
        .map(|i| files.row_data(i).unwrap().path.to_string())
        .collect()
}

#[test]
fn log_selection_loads_in_the_background() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let dir = tempfile::tempdir().unwrap();
    let git = Git::new(dir.path());
    git.run(["init", "-q", "-b", "main"]).unwrap();
    git.run(["config", "user.name", "T"]).unwrap();
    git.run(["config", "user.email", "t@example.com"]).unwrap();
    commit(&git, &[("a.txt", "a1\n")], "one");
    commit(&git, &[("a.txt", "a2\n"), ("b.txt", "b1\n")], "two");
    commit(&git, &[("b.txt", "b2\n")], "three");

    let dlg = log::open_for_test(dir.path().to_owned()).unwrap();
    dlg.show().unwrap();
    let weak = dlg.as_weak();
    // Rows: working tree, three, two, one. HEAD ("three") starts selected.
    assert!(
        spin_until({
            let weak = weak.clone();
            move || weak.upgrade().is_some_and(|d| file_paths(&d) == ["b.txt"])
        }),
        "HEAD's files load"
    );
    let w = dlg.window();
    // Two quick steps: only the last selection's result may stick.
    press(w, K::DownArrow);
    press(w, K::DownArrow);
    assert_eq!(dlg.get_current_row(), 3);
    assert!(spin_until({
        let weak = weak.clone();
        move || {
            weak.upgrade().is_some_and(|d| {
                let g = d.global::<DiffPane>();
                file_paths(&d) == ["a.txt"]
                    && g.get_path_name() == "a.txt"
                    && g.get_rows().row_count() > 0
            })
        }
    }));
    settle(150);
    assert_eq!(
        file_paths(&dlg),
        ["a.txt"],
        "a stale load never lands later"
    );
    assert_eq!(
        side_text(
            &dlg.global::<DiffPane>()
                .get_rows()
                .row_data(0)
                .unwrap()
                .rspans
        ),
        "a1"
    );

    // Shift+Up: "two" and "one" as a range: one^ (empty tree) .. two.
    shift(w, K::UpArrow);
    assert!(spin_until({
        let weak = weak.clone();
        move || {
            weak.upgrade()
                .is_some_and(|d| file_paths(&d) == ["a.txt", "b.txt"])
        }
    }));
    assert_eq!(dlg.get_files_note(), "");
    // The diff shows the kept file (a.txt), now empty tree -> two.
    assert!(spin_until({
        let weak = weak.clone();
        move || {
            weak.upgrade().is_some_and(|d| {
                d.global::<DiffPane>()
                    .get_rows()
                    .row_data(0)
                    .is_some_and(|r| {
                        side_text(&r.rspans) == "a2" && side_text(&r.lspans).is_empty()
                    })
            })
        }
    }));

    assert!(dlg.get_diff_visible());
    ctrl(w, "d");
    assert!(!dlg.get_diff_visible());
    ctrl(w, "d");

    // File-list menus: two commits get the two-revision Changed Files menu,
    // one commit keeps the single-version menu.
    let first_title = |d: &LogDialog| -> String {
        let blocks = d.global::<FileListBridge>().invoke_menu(1, 0);
        blocks
            .row_data(0)
            .and_then(|b| b.items.row_data(0))
            .map(|i| i.title.to_string())
            .unwrap_or_default()
    };
    // Rows: working tree, three, two, one. Select "three", Ctrl-click "one".
    let click_row = |row: i32, toggle: bool| dlg.invoke_row_pressed(row, toggle, false);
    click_row(1, false);
    click_row(3, true);
    assert!(spin_until({
        let weak = weak.clone();
        move || {
            weak.upgrade()
                .is_some_and(|d| file_paths(&d) == ["a.txt", "b.txt"])
        }
    }));
    assert_eq!(first_title(&dlg), "&Compare revisions");
    click_row(2, false);
    assert!(spin_until({
        let weak = weak.clone();
        move || {
            weak.upgrade()
                .is_some_and(|d| file_paths(&d) == ["a.txt", "b.txt"] && d.get_current_row() == 2)
        }
    }));
    settle(50);
    assert_eq!(first_title(&dlg), "Compare with base");

    // A file picked before the new selection's files arrive: the list and
    // diff follow the new selection (not the old pair), keeping the pick.
    // Each side's text, rows joined.
    let files_now = |d: &LogDialog, want: &[&str], path: &str, left: &str, right: &str| {
        let g = d.global::<DiffPane>();
        let rows = g.get_rows();
        let side = |f: fn(&koopagit_dialogs::DiffRow) -> String| {
            rows.iter().map(|r| f(&r)).collect::<String>()
        };
        file_paths(d) == want
            && g.get_path_name() == path
            && side(|r| side_text(&r.lspans)) == left
            && side(|r| side_text(&r.rspans)) == right
    };
    // "two" shows [a.txt, b.txt]; select "three" ([b.txt]) and, while it
    // loads, click b.txt in the old list.
    click_row(1, false);
    dlg.global::<FileListBridge>()
        .invoke_pressed(1, 1, false, false);
    assert!(spin_until({
        let weak = weak.clone();
        move || {
            weak.upgrade()
                .is_some_and(|d| files_now(&d, &["b.txt"], "b.txt", "b1", "b2"))
        }
    }));
    settle(150);
    assert!(
        files_now(&dlg, &["b.txt"], "b.txt", "b1", "b2"),
        "the old pair's diff never lands later"
    );
    assert_eq!(dlg.get_current_row(), 1);
    // Back to "two" and a whitespace/case change while it loads: the new
    // list keeps b.txt (now its second row) under the new pair.
    click_row(2, false);
    dlg.global::<DiffPane>().invoke_options_changed();
    assert!(spin_until({
        let weak = weak.clone();
        move || {
            weak.upgrade().is_some_and(|d| {
                files_now(&d, &["a.txt", "b.txt"], "b.txt", "", "b1") && d.get_files_current() == 1
            })
        }
    }));
    settle(150);
    assert!(files_now(&dlg, &["a.txt", "b.txt"], "b.txt", "", "b1"));
}
