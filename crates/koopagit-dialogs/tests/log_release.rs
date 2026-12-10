//! The Log's state and workers are dropped with its window (one test per
//! binary: the testing backend's event loop can be set up once per process).

mod common;

use common::*;
use koopagit_core::git_cli::Git;
use koopagit_dialogs::{log, worker};
use slint::{ComponentHandle, Model};

/// [`spin_until`] for after the last window closed, which ends a plain
/// `run_event_loop`.
fn spin_without_windows(done: impl Fn() -> bool + 'static) -> bool {
    let start = std::time::Instant::now();
    let done = std::rc::Rc::new(done);
    let timer = slint::Timer::default();
    {
        let done = done.clone();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(5),
            move || {
                if done() || start.elapsed() > std::time::Duration::from_secs(10) {
                    let _ = slint::quit_event_loop();
                }
            },
        );
    }
    slint::run_event_loop_until_quit().unwrap();
    timer.stop();
    done()
}

#[test]
fn the_log_is_released_with_its_window() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let dir = tempfile::tempdir().unwrap();
    let git = Git::new(dir.path());
    git.run(["init", "-q", "-b", "main"]).unwrap();
    git.run(["config", "user.name", "T"]).unwrap();
    git.run(["config", "user.email", "t@example.com"]).unwrap();
    for (i, name) in ["a.txt", "b.txt", "c.txt"].iter().enumerate() {
        std::fs::write(dir.path().join(name), format!("{i}\n")).unwrap();
        git.run(["add", "-A"]).unwrap();
        git.run(["commit", "-q", "-m", &format!("commit {i}")])
            .unwrap();
    }

    let before = worker::live_sinks();
    {
        let dlg = log::open_for_test(dir.path().to_owned()).unwrap();
        dlg.show().unwrap();
        assert!(worker::live_sinks() > before, "the Log's workers are live");
        let weak = dlg.as_weak();
        assert!(
            spin_until(move || weak
                .upgrade()
                .is_some_and(|d| d.get_files().row_count() > 0)),
            "HEAD's files are listed"
        );
        dlg.hide().unwrap();
    }
    assert!(
        spin_without_windows(move || worker::live_sinks() == before),
        "the Log's workers are dropped with it: {} live, {before} before",
        worker::live_sinks()
    );
}
