//! Long-lived windows: hidden kept windows are released, and a progress job's
//! `on_done` runs even when its window closed early.

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard};

use common::{settle_for, spin_until};
use koopagit_core::launcher::CloseOnEnd;
use koopagit_dialogs::progress::{Check, EndRules, PostAction, ProgressJob, When};
use koopagit_dialogs::*;
use slint::{ComponentHandle, Model};

static ENV: Mutex<()> = Mutex::new(());

/// Serialises the tests of this binary (they share the event loop) and points
/// `KOOPAGIT_SETTINGS` at a temporary file so no window geometry reaches the real one.
fn guard() -> (MutexGuard<'static, ()>, tempfile::TempDir) {
    let lock = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    // SAFETY: every test touching the variable holds `ENV`.
    unsafe { std::env::set_var("KOOPAGIT_SETTINGS", dir.path().join("settings.ini")) };
    (lock, dir)
}

fn hidden_kept_window_is_released() {
    let dlg = MessageBox::new().unwrap();
    dlg.show().unwrap();
    let weak = dlg.as_weak();
    keep_alive(dlg);

    settle_for(700);
    assert!(weak.upgrade().is_some(), "a shown window must stay alive");

    weak.upgrade().unwrap().hide().unwrap();
    let w = weak.clone();
    assert!(spin_until(move || w.upgrade().is_none()));
}

fn window_shown_again_before_the_sweep_stays() {
    let dlg = MessageBox::new().unwrap();
    dlg.show().unwrap();
    let weak = dlg.as_weak();
    keep_alive(dlg);
    weak.upgrade().unwrap().hide().unwrap();
    weak.upgrade().unwrap().show().unwrap();
    settle_for(700);
    assert!(weak.upgrade().is_some());
    weak.upgrade().unwrap().hide().unwrap();
    let w = weak.clone();
    assert!(spin_until(move || w.upgrade().is_none()));
}

fn on_done_runs_after_the_progress_window_closed_early(dir: &std::path::Path) {
    let done = Rc::new(Cell::new(false));
    let flag = done.clone();
    let job = ProgressJob {
        end: EndRules::default(),
        title: "Test".to_owned(),
        git: koopagit_core::git_cli::Git::new(dir),
        commands: vec![vec!["--version".to_owned()]],
        post_actions: Vec::new(),
        close_on_end: CloseOnEnd::Manual,
        prepare: None,
    };
    let dlg = progress::start(job, move |_| flag.set(true)).unwrap();
    dlg.hide().unwrap();
    drop(dlg);
    assert!(spin_until(move || done.get()));
}

/// A repository with one commit on `main`.
fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let git = koopagit_core::git_cli::Git::new(dir.path());
    for c in [
        vec!["init", "-q", "-b", "main"],
        vec!["config", "user.name", "T"],
        vec!["config", "user.email", "t@e"],
        vec!["config", "commit.gpgsign", "false"],
        vec!["commit", "-q", "--allow-empty", "-m", "one"],
    ] {
        git.run(c).unwrap();
    }
    dir
}

/// `EndRules::fail_if` turns a success into a failure with an extra output line.
fn a_success_whose_check_holds_ends_as_a_failure(repo: &std::path::Path) {
    let result = Rc::new(Cell::new(None));
    let r = result.clone();
    let job = ProgressJob {
        end: EndRules {
            fail_if: Some((Check::OnBranch, "Has merge conflict")),
            notice: None,
            ..EndRules::default()
        },
        title: "Test".to_owned(),
        git: koopagit_core::git_cli::Git::new(repo),
        commands: vec![vec!["--version".to_owned()]],
        post_actions: vec![
            PostAction::on_success("Pull", koopagit_core::launcher::Invocation::new("pull")),
            PostAction::launch(
                "Resolve",
                When::FailureIf(Check::OnBranch),
                koopagit_core::launcher::Invocation::new("resolve"),
            ),
        ],
        close_on_end: CloseOnEnd::Manual,
        prepare: None,
    };
    let dlg = progress::start(job, move |ok| r.set(Some(ok))).unwrap();
    let r = result.clone();
    assert!(spin_until(move || r.get().is_some()));
    assert_eq!(result.get(), Some(false));
    let d = dlg.as_weak();
    assert!(spin_until(move || !d.upgrade().unwrap().get_running()));
    assert!(dlg.get_output().contains("Has merge conflict"));
    assert_eq!(dlg.get_current_line(), "Has merge conflict");
    let labels: Vec<String> = dlg
        .get_post_actions()
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(labels, ["Resolve"]);
    dlg.hide().unwrap();
}

/// "Retry" runs the job again in a new window and calls `on_done` again.
fn retry_runs_the_job_again(repo: &std::path::Path) {
    let calls = Rc::new(Cell::new(0));
    let c = calls.clone();
    let job = ProgressJob {
        end: EndRules::default(),
        title: "Test".to_owned(),
        git: koopagit_core::git_cli::Git::new(repo),
        commands: vec![vec![
            "rev-parse".to_owned(),
            "--verify".to_owned(),
            "nope".to_owned(),
        ]],
        post_actions: vec![PostAction::rerun("Retry", When::Failure)],
        close_on_end: CloseOnEnd::Manual,
        prepare: None,
    };
    let dlg = progress::start(job, move |_| c.set(c.get() + 1)).unwrap();
    let n = calls.clone();
    assert!(spin_until(move || n.get() == 1));
    let d = dlg.as_weak();
    assert!(spin_until(move || {
        d.upgrade().unwrap().get_post_actions().row_count() == 1
    }));
    dlg.invoke_post_action(0);
    assert!(!dlg.window().is_visible());
    let n = calls.clone();
    assert!(spin_until(move || n.get() == 2));
}

/// The Slint platform can be set once per process and windows belong to the thread that made
/// them, so the scenarios run one after another in a single test.
#[test]
fn long_lived_windows() {
    let (_g, dir) = guard();
    i_slint_backend_testing::init_integration_test_with_system_time();
    // Slint ends the event loop when the last window hides, so one window stays shown.
    let anchor = MessageBox::new().unwrap();
    anchor.show().unwrap();
    hidden_kept_window_is_released();
    window_shown_again_before_the_sweep_stays();
    on_done_runs_after_the_progress_window_closed_early(dir.path());
    let repo = repo();
    a_success_whose_check_holds_ends_as_a_failure(repo.path());
    retry_runs_the_job_again(repo.path());
    anchor.hide().unwrap();
}
