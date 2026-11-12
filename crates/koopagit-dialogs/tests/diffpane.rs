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

fn two_block_diff() -> koopagit_core::diffload::FileDiff {
    use koopagit_core::diffload::{Content, file_diff};
    let old = Content::Text("line a\nline b\nline c\nline d\nline e\nline f\nline g\n".into());
    let new = Content::Text("line a\nline B\nline c\nline d\nline e\nline F\nline g\n".into());
    let d = file_diff(&old, &new, &Default::default());
    assert_eq!(d.blocks.len(), 2);
    d
}

#[test]
fn pane_model_sets_rows_and_walks_changes() {
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, DiffViewer};
    use slint::Model;
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    let d = std::rc::Rc::new(two_block_diff());
    let blocks = d.blocks.clone();
    pane.set(d, "left.txt", "right.txt");
    let g = dlg.global::<DiffPane>();
    assert_eq!(g.get_rows().row_count(), 7);
    assert_eq!(g.get_right_title(), "right.txt");
    assert_eq!(g.get_current(), blocks[0] as i32);
    assert!(pane.next_change());
    assert_eq!(g.get_current(), blocks[1] as i32);
    assert!(!pane.next_change());
    assert!(pane.previous_change());
    assert_eq!(g.get_current(), blocks[0] as i32);
    pane.clear();
    assert_eq!(g.get_rows().row_count(), 0);
    assert_eq!(g.get_current(), -1);
}

fn file_rows(n: usize) -> slint::ModelRc<koopagit_dialogs::FileRow> {
    let rows: Vec<koopagit_dialogs::FileRow> = (0..n)
        .map(|i| koopagit_dialogs::FileRow {
            path: format!("f{i}.txt").into(),
            ..Default::default()
        })
        .collect();
    slint::ModelRc::new(slint::VecModel::from(rows))
}

#[test]
fn ctrl_arrows_in_a_file_list_are_offered_to_the_dialog() {
    use koopagit_dialogs::{FileDiffDialog, FileListBridge};
    use std::cell::RefCell;
    use std::rc::Rc;
    init();
    let dlg = FileDiffDialog::new().unwrap();
    dlg.set_rows(file_rows(3));
    let bridge = dlg.global::<FileListBridge>();
    let steps = Rc::new(RefCell::new(Vec::new()));
    let accept = Rc::new(std::cell::Cell::new(true));
    {
        let (steps, accept) = (steps.clone(), accept.clone());
        bridge.on_change_step(move |list, step| {
            steps.borrow_mut().push((list, step));
            accept.get()
        });
    }
    bridge.on_key(|_, code, _| if code == 1 { 1 } else { 0 });
    dlg.show().unwrap();
    let w = dlg.window();
    ctrl(w, K::DownArrow);
    assert_eq!(*steps.borrow(), [(1, 1)]);
    assert_eq!(dlg.get_current_row(), -1, "the row stays");
    ctrl(w, K::UpArrow);
    assert_eq!(*steps.borrow(), [(1, 1), (1, -1)]);
    // Not taken: the list handles the key as before.
    accept.set(false);
    ctrl(w, K::DownArrow);
    assert_eq!(dlg.get_current_row(), 1);
}

#[test]
fn shift_wheel_scrolls_both_sides_horizontally_and_clamps() {
    use koopagit_core::diffload::{Content, file_diff};
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, DiffViewer};
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    dlg.show().unwrap();
    dlg.window()
        .set_size(slint::LogicalSize::new(1000.0, 600.0));
    let long = "x".repeat(400);
    let old = Content::Text("a\n".into());
    let new = Content::Text(format!("a\n{long}\n"));
    pane.set(
        std::rc::Rc::new(file_diff(&old, &new, &Default::default())),
        "l",
        "r",
    );
    let g = dlg.global::<DiffPane>();
    assert_eq!(g.get_max_cols(), 400);
    assert_eq!(g.get_h_offset(), 0.0);
    let w = dlg.window();
    let at = slint::LogicalPosition::new(300.0, 200.0);
    w.dispatch_event(WindowEvent::KeyPressed {
        text: slint::platform::Key::Shift.into(),
    });
    w.dispatch_event(WindowEvent::PointerMoved { position: at });
    w.dispatch_event(WindowEvent::PointerScrolled {
        position: at,
        delta_x: 0.0,
        delta_y: -50.0,
    });
    let moved = g.get_h_offset();
    assert!(moved > 0.0, "shift+wheel scrolls right, got {moved}");
    w.dispatch_event(WindowEvent::PointerScrolled {
        position: at,
        delta_x: 0.0,
        delta_y: 100000.0,
    });
    assert_eq!(g.get_h_offset(), 0.0, "clamped at the left edge");
    w.dispatch_event(WindowEvent::PointerScrolled {
        position: at,
        delta_x: 0.0,
        delta_y: -1000000.0,
    });
    let max = g.get_h_offset();
    assert!(max > moved && max < 400.0 * g.get_char_width());
    w.dispatch_event(WindowEvent::KeyReleased {
        text: slint::platform::Key::Shift.into(),
    });
    // A new file starts at the left again.
    pane.set(
        std::rc::Rc::new(file_diff(&old, &new, &Default::default())),
        "l",
        "r",
    );
    assert_eq!(g.get_h_offset(), 0.0);
}
