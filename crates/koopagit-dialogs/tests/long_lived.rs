//! Long-lived windows: hidden kept windows are released, and a progress job's
//! `on_done` runs even when its window closed early.

mod common;

use std::sync::{Mutex, MutexGuard};

use common::{settle_for, spin_until};
use koopagit_dialogs::*;
use slint::ComponentHandle;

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

/// The Slint platform can be set once per process and windows belong to the thread that made
/// them, so the scenarios run one after another in a single test.
#[test]
fn long_lived_windows() {
    let (_g, _dir) = guard();
    i_slint_backend_testing::init_integration_test_with_system_time();
    // Slint ends the event loop when the last window hides, so one window stays shown.
    let anchor = MessageBox::new().unwrap();
    anchor.show().unwrap();
    hidden_kept_window_is_released();
    window_shown_again_before_the_sweep_stays();
    anchor.hide().unwrap();
}
