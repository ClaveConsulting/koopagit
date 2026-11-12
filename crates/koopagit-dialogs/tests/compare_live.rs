//! Compare Revisions with its built-in diff, on a real repository and a
//! running event loop (the testing backend allows one such test per binary).

mod common;

use std::time::{Duration, Instant};

use common::*;
use koopagit_core::git_cli::Git;
use koopagit_dialogs::diffpane::side_text;
use koopagit_dialogs::{DiffPane, filediff};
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

fn commit(git: &Git, files: &[(&str, &str)], msg: &str) -> String {
    for (name, text) in files {
        std::fs::write(git.workdir().join(name), text).unwrap();
    }
    git.run(["add", "-A"]).unwrap();
    git.run(["commit", "-q", "-m", msg]).unwrap();
    git.run(["rev-parse", "HEAD"]).unwrap().trim().to_owned()
}

#[test]
fn compare_revisions_browses_diffs_in_place() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let dir = tempfile::tempdir().unwrap();
    let git = Git::new(dir.path());
    git.run(["init", "-q", "-b", "main"]).unwrap();
    git.run(["config", "user.name", "T"]).unwrap();
    git.run(["config", "user.email", "t@example.com"]).unwrap();
    let c1 = commit(
        &git,
        &[("a.rs", "let x = 1;\nsame\n"), ("b.txt", "b1\n")],
        "one",
    );
    let c2 = commit(
        &git,
        &[("a.rs", "let x = 2;\nsame\n"), ("b.txt", "b2\n")],
        "two",
    );

    let dlg = filediff::open_for_test(dir.path().to_owned(), &c1, &c2).unwrap();
    dlg.show().unwrap();
    let w = dlg.window();
    let weak = dlg.as_weak();
    let shows = move |name: &'static str| {
        let weak = weak.clone();
        move || {
            weak.upgrade().is_some_and(|d| {
                let g = d.global::<DiffPane>();
                g.get_right_title().starts_with(name) && g.get_rows().row_count() > 0
            })
        }
    };
    assert!(
        spin_until(shows("a.rs")),
        "the first file's diff shows on open"
    );
    assert_eq!(dlg.get_current_row(), 0);
    let g = dlg.global::<DiffPane>();
    let row = g.get_rows().row_data(0).unwrap();
    assert_eq!(side_text(&row.rspans), "let x = 2;");
    // The colouring arrives after the plain diff, from the worker: `let` is a
    // keyword (class 1), and the text is unchanged.
    let weak = dlg.as_weak();
    assert!(
        spin_until(move || {
            weak.upgrade().is_some_and(|d| {
                let r = d.global::<DiffPane>().get_rows().row_data(0).unwrap();
                r.rspans.iter().any(|s| s.cls == 1)
            })
        }),
        "syntax colouring follows the plain diff"
    );
    let row = g.get_rows().row_data(0).unwrap();
    assert_eq!(side_text(&row.rspans), "let x = 2;");
    assert_eq!(side_text(&row.lspans), "let x = 1;");

    press(w, K::DownArrow);
    assert!(spin_until(shows("b.txt")), "second file's diff replaces it");
    assert_eq!(dlg.get_current_row(), 1);

    // Ctrl+Down steps through changes and keeps the file.
    ctrl(w, K::DownArrow);
    assert_eq!(dlg.get_current_row(), 1);
    assert!(dlg.window().is_visible());
}
