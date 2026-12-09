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
use koopagit_dialogs::progress::{self, ProgressJob};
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

#[test]
fn close_while_running_waits_for_git_then_closes() {
    let tmp = tempfile::tempdir().unwrap();
    // A settings file of its own: ConfirmKillProcess off, and window
    // geometry not written to the user's settings.
    // SAFETY: the only test in this binary; set before any thread reads it.
    unsafe { std::env::set_var("KOOPAGIT_SETTINGS", tmp.path().join("settings.ini")) };
    i_slint_backend_testing::init_integration_test_with_system_time();
    let pid_file = tmp.path().join("pid");
    let script = format!(
        "echo $$ > '{0}'; sleep 60 & echo $! >> '{0}'; wait",
        pid_file.display()
    );
    let job = ProgressJob {
        title: "test".into(),
        git: Git::with_exe("/bin/sh", tmp.path()),
        commands: vec![vec!["-c".into(), script]],
        post_actions: Vec::new(),
        close_on_end: CloseOnEnd::Manual,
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
