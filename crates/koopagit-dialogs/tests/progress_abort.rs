//! The progress dialog's title-bar close while git runs is Abort, and the
//! window closes only after git and what it started have exited (#35).
#![cfg(unix)]

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use common::*;
use koopagit_core::git_cli::Git;
use koopagit_core::launcher::CloseOnEnd;
use koopagit_dialogs::progress::{self, EndRules, ProgressJob};
use slint::ComponentHandle;
use slint::platform::WindowEvent;

fn pids(file: &std::path::Path) -> Vec<i32> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .collect()
}

/// Polls `kill(pid, 0)` for up to 5 s: an orphan is reaped a moment after it dies.
fn gone(pid: i32) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        let r = std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        if !r.success() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// One test, so the event loop and the settings variable are set up once.
#[test]
fn close_while_running_stops_git_then_closes() {
    let tmp = tempfile::tempdir().unwrap();
    // A settings file of its own: ConfirmKillProcess off, and window
    // geometry not written to the user's settings.
    // SAFETY: the only test in this binary; set before any thread reads it.
    unsafe { std::env::set_var("KOOPAGIT_SETTINGS", tmp.path().join("settings.ini")) };
    i_slint_backend_testing::init_integration_test_with_system_time();
    close_while_running_waits_for_git_then_closes(tmp.path());
    close_after_git_exited_but_before_the_end_is_shown_still_aborts(tmp.path());
}

fn close_while_running_waits_for_git_then_closes(tmp: &std::path::Path) {
    let pid_file = tmp.join("pid");
    let script = format!(
        "echo $$ > '{0}'; sleep 60 & echo $! >> '{0}'; wait",
        pid_file.display()
    );
    let job = ProgressJob {
        end: EndRules::default(),
        title: "test".into(),
        git: Git::with_exe("/bin/sh", tmp),
        commands: vec![vec!["-c".into(), script]],
        post_actions: Vec::new(),
        close_on_end: CloseOnEnd::Manual,
        prepare: None,
    };
    let done = Rc::new(Cell::new(None::<bool>));
    let d = done.clone();
    let dlg = progress::start(job, move |ok| d.set(Some(ok))).unwrap();

    let file = pid_file.clone();
    assert!(spin_until(move || pids(&file).len() == 2));
    let started = pids(&pid_file);

    dlg.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(dlg.window().is_visible(), "closed before git was stopped");
    assert_eq!(done.get(), None, "on_done fired before git was stopped");

    let d = done.clone();
    assert!(spin_until(move || d.get().is_some()));
    assert_eq!(done.get(), Some(false));
    // The window hides in the same closure that fires on_done.
    assert!(!dlg.window().is_visible());
    for pid in started {
        assert!(gone(pid), "pid {pid} survived the abort");
    }
}

/// Git has exited 0, but the UI thread has not yet shown the end: an abort
/// requested now still closes the window and reports failure.
fn close_after_git_exited_but_before_the_end_is_shown_still_aborts(tmp: &std::path::Path) {
    let job = ProgressJob {
        end: EndRules::default(),
        title: "test".into(),
        git: Git::with_exe("/bin/sh", tmp),
        commands: vec![vec!["-c".into(), "exit 0".into()]],
        post_actions: Vec::new(),
        close_on_end: CloseOnEnd::Manual,
        prepare: None,
    };
    let done = Rc::new(Cell::new(None::<bool>));
    let d = done.clone();
    let dlg = progress::start(job, move |ok| d.set(Some(ok))).unwrap();
    // The event loop does not run: the job's end waits in its queue.
    std::thread::sleep(Duration::from_millis(500));
    dlg.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(dlg.window().is_visible());
    let d = done.clone();
    assert!(spin_until(move || d.get().is_some()));
    assert_eq!(done.get(), Some(false));
    assert!(!dlg.window().is_visible());
}
