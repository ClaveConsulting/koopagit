//! The built-in diff pane and its pieces: the splitter, the pane's keys, and
//! the Log/Compare Revisions keys that drive it.

mod common;

use common::*;
use slint::ComponentHandle;
use slint::platform::{PointerEventButton, WindowEvent};

slint::slint! {
    import { Splitter } from "../koopagit-ui/ui/splitter.slint";
    export component SplitterHost inherits Window {
        width: 1000px;
        height: 400px;
        in-out property <length> pos: 300px;
        in-out property <int> moves;
        HorizontalLayout {
            Rectangle { width: s.position; }
            s := Splitter {
                position <=> root.pos;
                maximum: 700px;
                moved => { root.moves += 1; }
            }
            Rectangle { }
        }
    }
}

fn drag(win: &slint::Window, from: (f32, f32), to: &[(f32, f32)]) {
    let button = PointerEventButton::Left;
    let p = |(x, y): (f32, f32)| slint::LogicalPosition::new(x, y);
    win.dispatch_event(WindowEvent::PointerMoved { position: p(from) });
    win.dispatch_event(WindowEvent::PointerPressed {
        position: p(from),
        button,
    });
    for &t in to {
        win.dispatch_event(WindowEvent::PointerMoved { position: p(t) });
    }
    let last = to.last().copied().unwrap_or(from);
    win.dispatch_event(WindowEvent::PointerReleased {
        position: p(last),
        button,
    });
}

#[test]
fn splitter_drags_and_clamps() {
    init();
    let host = SplitterHost::new().unwrap();
    host.show().unwrap();
    drag(
        host.window(),
        (302.0, 200.0),
        &[(380.0, 200.0), (452.0, 200.0)],
    );
    assert_eq!(host.get_pos(), 450.0);
    assert_eq!(host.get_moves(), 1);
    drag(host.window(), (452.0, 200.0), &[(950.0, 200.0)]);
    assert_eq!(host.get_pos(), 700.0);
    drag(host.window(), (702.0, 200.0), &[(10.0, 200.0)]);
    assert_eq!(host.get_pos(), 120.0);
    assert_eq!(host.get_moves(), 3);
}
