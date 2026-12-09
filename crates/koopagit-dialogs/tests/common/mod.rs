//! Headless key-event helpers shared by the `keyboard_*` tests.
#![allow(dead_code)]

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::platform::{Key, WindowEvent};

#[allow(unused_imports)]
pub use slint::platform::Key as K;

/// Runs the event loop until `done` holds (or ten seconds pass), then returns
/// whether it holds. Asks the loop to quit exactly once: the testing backend
/// keeps quit requests queued, so a second one would end the next
/// `run_event_loop` call at once. Panics if the loop ends early anyway.
pub fn spin_until(done: impl Fn() -> bool + 'static) -> bool {
    const TIMEOUT: Duration = Duration::from_secs(10);
    let start = Instant::now();
    let done = Rc::new(done);
    let quit_requested = Rc::new(Cell::new(false));
    let timer = slint::Timer::default();
    {
        let done = done.clone();
        let quit_requested = quit_requested.clone();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(5),
            move || {
                if quit_requested.get() {
                    return;
                }
                if done() || start.elapsed() > TIMEOUT {
                    quit_requested.set(true);
                    let _ = slint::quit_event_loop();
                }
            },
        );
    }
    slint::run_event_loop().unwrap();
    let held = done();
    assert!(
        held || start.elapsed() >= TIMEOUT,
        "the event loop quit before the condition held or the timeout ran out"
    );
    held
}

/// Runs the event loop for `ms` milliseconds so queued work can finish.
pub fn settle_for(ms: u64) {
    slint::Timer::single_shot(Duration::from_millis(ms), || {
        let _ = slint::quit_event_loop();
    });
    slint::run_event_loop().unwrap();
}

/// Must run before the first window of a test thread is created.
pub fn init() {
    i_slint_backend_testing::init_no_event_loop();
}

pub fn press(win: &slint::Window, text: impl Into<slint::SharedString>) {
    let text = text.into();
    win.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    win.dispatch_event(WindowEvent::KeyReleased { text });
}

/// Presses `key` while holding every key in `modifiers` (e.g. `[Key::Control, Key::Shift]`).
pub fn chord<const N: usize>(
    win: &slint::Window,
    modifiers: [Key; N],
    key: impl Into<slint::SharedString>,
) {
    for m in modifiers {
        win.dispatch_event(WindowEvent::KeyPressed { text: m.into() });
    }
    press(win, key);
    for m in modifiers.into_iter().rev() {
        win.dispatch_event(WindowEvent::KeyReleased { text: m.into() });
    }
}

pub fn ctrl(win: &slint::Window, key: impl Into<slint::SharedString>) {
    chord(win, [Key::Control], key);
}

pub fn alt(win: &slint::Window, key: impl Into<slint::SharedString>) {
    chord(win, [Key::Alt], key);
}

pub fn shift(win: &slint::Window, key: impl Into<slint::SharedString>) {
    chord(win, [Key::Shift], key);
}

/// Types plain text into whatever has focus.
pub fn type_text(win: &slint::Window, text: &str) {
    for c in text.chars() {
        press(win, c.to_string());
    }
}

/// Presses and releases `button` at a window position.
pub fn click(win: &slint::Window, x: f32, y: f32, button: slint::platform::PointerEventButton) {
    let position = slint::LogicalPosition::new(x, y);
    win.dispatch_event(WindowEvent::PointerMoved { position });
    win.dispatch_event(WindowEvent::PointerPressed { position, button });
    win.dispatch_event(WindowEvent::PointerReleased { position, button });
}

/// A call counter and a callback that bumps it.
pub fn counter() -> (Rc<Cell<u32>>, impl Fn() + 'static) {
    let n = Rc::new(Cell::new(0));
    let c = n.clone();
    (n, move || c.set(c.get() + 1))
}

/// Access keys are off on macOS by default; tests turn them on everywhere.
#[macro_export]
macro_rules! enable_access_keys {
    ($dlg:expr) => {
        $dlg.global::<koopagit_dialogs::KeyboardPrefs>()
            .set_access_keys(true)
    };
}
