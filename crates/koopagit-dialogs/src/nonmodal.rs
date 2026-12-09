//! Keeping non-blocking windows (opened from inside another dialog's event
//! loop) alive until they are hidden.
//!
//! Slint holds a strong reference to a window only while it is shown, so the
//! registry covers the step from "hidden" to "dropped". A repeated timer drops
//! the entries whose window is no longer visible. Nothing is ever dropped from
//! `keep_alive` itself: it is often called from a callback of another kept
//! window that has just hidden itself, and a window must not be dropped inside
//! its own callback.

use std::any::Any;
use std::cell::RefCell;
use std::time::Duration;

use slint::ComponentHandle;

/// How often hidden windows are released (the interval the window memory timer uses).
const SWEEP_INTERVAL: Duration = Duration::from_millis(500);

struct Entry {
    visible: Box<dyn Fn() -> bool>,
    /// Owns the component handle; dropping the entry drops the window.
    _handle: Box<dyn Any>,
}

thread_local! {
    static WINDOWS: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
    static SWEEPER: slint::Timer = slint::Timer::default();
}

/// Holds a component handle so its window stays open after the caller returns.
/// The handle is released some time after the window is hidden.
pub fn keep_alive<C: ComponentHandle + 'static>(handle: C) {
    let weak = handle.as_weak();
    let visible = Box::new(move || weak.upgrade().is_some_and(|c| c.window().is_visible()));
    let start = WINDOWS.with(|w| {
        let mut w = w.borrow_mut();
        w.push(Entry {
            visible,
            _handle: Box::new(handle),
        });
        w.len() == 1
    });
    if start {
        SWEEPER.with(|t| t.start(slint::TimerMode::Repeated, SWEEP_INTERVAL, sweep));
    }
}

fn sweep() {
    // Taken out of the cell first, so a window's drop code can call `keep_alive`.
    let (dead, now_empty) = WINDOWS.with(|w| {
        let mut w = w.borrow_mut();
        let (alive, dead): (Vec<Entry>, Vec<Entry>) = w.drain(..).partition(|e| (e.visible)());
        *w = alive;
        (dead, w.is_empty())
    });
    drop(dead);
    if now_empty {
        // A drop above may have registered a new window; only stop when still empty.
        if WINDOWS.with(|w| w.borrow().is_empty()) {
            SWEEPER.with(|t| t.stop());
        }
    }
}
