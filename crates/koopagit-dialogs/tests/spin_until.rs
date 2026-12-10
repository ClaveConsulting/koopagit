//! The test helpers that run the event loop are not cut short by a quit that
//! a window's hide queued during an earlier run.

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::{settle_for, spin_until};
use koopagit_dialogs::MessageBox;
use slint::ComponentHandle;

/// Hiding the last window queues a quit. When the helper's own quit is queued
/// in the same pass, the second one is left over for the next run.
fn queue_a_second_quit() {
    let dlg = MessageBox::new().unwrap();
    dlg.show().unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let d = done.clone();
    slint::invoke_from_event_loop(move || {
        d.store(true, Ordering::SeqCst);
        // Long enough for the helper's 5 ms timer to fire before the hide.
        std::thread::sleep(Duration::from_millis(30));
    })
    .unwrap();
    dlg.as_weak()
        .upgrade_in_event_loop(|d| d.hide().unwrap())
        .unwrap();
    let d = done.clone();
    assert!(spin_until(move || d.load(Ordering::SeqCst)));
    drop(dlg);
}

/// One test, so the event loop is set up once.
#[test]
fn a_hide_in_an_earlier_run_does_not_end_the_next_run() {
    i_slint_backend_testing::init_integration_test_with_system_time();

    queue_a_second_quit();
    let later = Rc::new(Cell::new(false));
    let l = later.clone();
    slint::Timer::single_shot(Duration::from_millis(50), move || l.set(true));
    let l = later.clone();
    assert!(spin_until(move || l.get()));

    queue_a_second_quit();
    let start = Instant::now();
    settle_for(100);
    assert!(
        start.elapsed() >= Duration::from_millis(100),
        "settle_for ended after {:?}",
        start.elapsed()
    );
}
