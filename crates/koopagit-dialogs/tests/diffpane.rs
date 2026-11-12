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

/// Drags 40 px (up or left) from each of `starts` in turn until `moved`
/// reports the drag took; the start that worked.
fn find_splitter(
    win: &slint::Window,
    starts: impl IntoIterator<Item = (f32, f32)>,
    vertical: bool,
    moved: impl Fn() -> bool,
) -> Option<(f32, f32)> {
    starts.into_iter().find(|&(x, y)| {
        let to = if vertical {
            (x, y - 40.0)
        } else {
            (x - 40.0, y)
        };
        drag(win, (x, y), &[to]);
        moved()
    })
}

#[test]
fn remembered_pane_sizes_too_big_for_the_window_stay_draggable() {
    use koopagit_dialogs::{FileDiffDialog, LogDialog};
    init();
    let size = slint::LogicalSize::new(900.0, 700.0);
    let new_log = || {
        let d = LogDialog::new().unwrap();
        d.set_left_width(1000.0);
        d.set_list_height(900.0);
        d.set_message_height(400.0);
        d.show().unwrap();
        d.window().set_size(size);
        d
    };
    // The left column's divider is on screen, with the diff column right of
    // it; dragging starts from where it is drawn.
    let d = new_log();
    let at = find_splitter(
        d.window(),
        (0..450).map(|i| (i as f32 * 2.0, 400.0)),
        false,
        || d.get_left_width() != 1000.0,
    );
    let (x, _) = at.expect("the Log's column divider is in the window");
    assert!(x <= 900.0 - 300.0, "the diff column keeps 300 px: {x}");
    assert!(d.get_left_width() <= x - 30.0);
    // The list/message divider (first from the top) and the message/files
    // divider (first from the bottom) too.
    let d = new_log();
    let at = find_splitter(
        d.window(),
        (0..350).map(|i| (100.0, i as f32 * 2.0)),
        true,
        || d.get_list_height() != 900.0,
    );
    assert!(at.is_some_and(|(_, y)| y < 700.0 - 100.0));
    let d = new_log();
    let at = find_splitter(
        d.window(),
        (0..350).map(|i| (100.0, 700.0 - i as f32 * 2.0)),
        true,
        || d.get_message_height() != 400.0,
    );
    assert!(at.is_some_and(|(_, y)| y < 700.0 - 80.0), "{at:?}");

    // Compare Revisions: a remembered list wider than the window.
    let c = FileDiffDialog::new().unwrap();
    c.set_list_width(1100.0);
    c.show().unwrap();
    c.window().set_size(slint::LogicalSize::new(800.0, 600.0));
    let at = find_splitter(
        c.window(),
        (0..400).map(|i| (i as f32 * 2.0, 450.0)),
        false,
        || c.get_list_width() != 1100.0,
    );
    let (x, _) = at.expect("Compare's divider is in the window");
    assert!(x <= 800.0 - 300.0, "the diff column keeps 300 px: {x}");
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

#[test]
fn the_same_file_diffed_again_keeps_the_place() {
    use koopagit_core::compare::{RevPair, Side};
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, DiffViewer};
    use std::rc::Rc;
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    let g = dlg.global::<DiffPane>();
    let pair = |id: &str| RevPair {
        base: Side::EmptyTree,
        target: Side::Commit(id.into()),
        note: None,
    };
    let d = Rc::new(two_block_diff());
    let blocks = d.blocks.clone();
    pane.show_file(&pair("a"), "x.txt", d.clone(), "l", "r");
    assert_eq!(g.get_path_name(), "x.txt");
    assert_eq!(g.get_current(), blocks[0] as i32);
    assert!(pane.next_change());
    g.set_scroll_y(-40.0);
    // Diffed again (whitespace/case options changed): the place stays.
    pane.show_file(&pair("a"), "x.txt", d.clone(), "l", "r");
    assert_eq!(g.get_current(), blocks[1] as i32);
    assert_eq!(g.get_scroll_y(), -40.0);
    // Another file, or the same path under another pair, starts over.
    pane.show_file(&pair("a"), "y.txt", d.clone(), "l", "r");
    assert_eq!(g.get_current(), blocks[0] as i32);
    assert!(pane.next_change());
    pane.show_file(&pair("b"), "y.txt", d.clone(), "l", "r");
    assert_eq!(g.get_current(), blocks[0] as i32);
    // After `clear` nothing counts as the same file.
    assert!(pane.next_change());
    pane.clear();
    pane.show_file(&pair("b"), "y.txt", d, "l", "r");
    assert_eq!(g.get_current(), blocks[0] as i32);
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

/// 41 lines with line 10 changed: a 7-line fold above the change and a
/// 27-line fold below it.
fn one_change_in_41_lines() -> koopagit_core::diffload::FileDiff {
    use koopagit_core::diffload::{Content, file_diff};
    let old: String = (0..41).map(|i| format!("line {i}\n")).collect();
    let new = old.replace("line 10\n", "line ten\n");
    file_diff(
        &Content::Text(old),
        &Content::Text(new),
        &Default::default(),
    )
}

#[test]
fn clicking_a_fold_bar_expands_it() {
    use koopagit_core::highlight::{Span, TokenClass};
    use koopagit_dialogs::diffpane::{DiffPaneModel, Highlight};
    use koopagit_dialogs::{DiffPane, DiffViewer};
    use slint::Model;
    use std::rc::Rc;
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    dlg.show().unwrap();
    dlg.window()
        .set_size(slint::LogicalSize::new(1000.0, 600.0));
    let d = Rc::new(one_change_in_41_lines());
    pane.set(d.clone(), "l", "r");
    let g = dlg.global::<DiffPane>();
    // Fold(0, 7), rows 7..=13 around the change at 10, Fold(14, 27).
    assert_eq!(g.get_rows().row_count(), 9);
    let row = |i: usize| g.get_rows().row_data(i).unwrap();
    assert_eq!((row(0).kind, row(0).fold), (4, 7));
    assert_eq!((row(8).kind, row(8).fold), (4, 27));
    // The current block is FileDiff row 10, view row 4.
    assert_eq!(g.get_current(), 10);
    assert_eq!((g.get_current_start(), g.get_current_end()), (4, 5));
    assert_eq!(g.get_marks().row_count(), 1);

    // Colouring lands on the shown rows and survives an expansion.
    let keyword = Some(vec![
        vec![Span {
            col: 0,
            len: 4,
            class: TokenClass::Keyword,
        }];
        41
    ]);
    pane.set_highlight(&Highlight {
        left: keyword.clone(),
        right: keyword,
    });
    assert_eq!(row(1).lspans.row_data(0).unwrap().cls, 1);

    // The ruler maps fractions of the whole file to list rows: a fold bar
    // where that part is folded.
    assert_eq!(g.invoke_ruler_row(0.0), 0);
    assert_eq!(g.invoke_ruler_row(10.5 / 41.0), 4);
    assert_eq!(g.invoke_ruler_row(0.9), 8);

    // Click up the left side from the bottom (left clicks on text rows do
    // nothing): the bottom bar opens first, then the top one.
    g.set_scroll_y(0.0);
    let w = dlg.window();
    let mut y = 590.0;
    let mut click_until = |rows: usize| {
        while y > 0.0 && g.get_rows().row_count() != rows {
            let at = slint::LogicalPosition::new(300.0, y);
            let button = PointerEventButton::Left;
            w.dispatch_event(WindowEvent::PointerMoved { position: at });
            w.dispatch_event(WindowEvent::PointerPressed {
                position: at,
                button,
            });
            w.dispatch_event(WindowEvent::PointerReleased {
                position: at,
                button,
            });
            y -= 6.0;
        }
        g.get_rows().row_count()
    };
    assert_eq!(click_until(9 - 1 + 27), 35, "the bottom bar opens");
    assert_eq!(click_until(35 - 1 + 7), 41, "the top bar opens");
    assert_eq!((row(0).kind, row(0).lno.as_str()), (0, "1"));
    assert_eq!(row(0).lspans.row_data(0).unwrap().cls, 1);
    // The current block moved down with the rows above it.
    assert_eq!(g.get_current(), 10);
    assert_eq!((g.get_current_start(), g.get_current_end()), (10, 11));
    assert!(!pane.next_change(), "the only change");

    // A new file starts folded again; the whole-file view folds nothing.
    pane.set(d.clone(), "l", "r");
    assert_eq!(g.get_rows().row_count(), 9);
    pane.set_whole_file(true);
    assert!(g.get_whole_file());
    assert_eq!(g.get_rows().row_count(), 41);
    assert_eq!((g.get_current_start(), g.get_current_end()), (10, 11));
    pane.set_whole_file(false);
    assert_eq!(g.get_rows().row_count(), 9);
}

#[test]
fn ruler_thumb_and_marks_share_whole_file_fractions() {
    use koopagit_core::diffload::{Content, file_diff};
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, DiffViewer};
    use slint::Model;
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    // 200 lines, changes at lines 5 and 190: most of the file folds away, so
    // shown-row fractions and whole-file fractions differ widely.
    let old: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let new = old
        .replace("line 5\n", "line 5x\n")
        .replace("line 190\n", "line 190x\n");
    let d = file_diff(
        &Content::Text(old),
        &Content::Text(new),
        &Default::default(),
    );
    pane.set(std::rc::Rc::new(d), "l", "r");
    let g = dlg.global::<DiffPane>();
    assert_eq!(g.get_rows().row_count(), 18, "folded");
    let marks: Vec<_> = g.get_marks().iter().collect();
    assert_eq!(marks.len(), 2);
    // A list five rows tall.
    let height = 5.0 * g.get_row_height();
    let thumb = || {
        let y = g.get_scroll_y();
        (g.invoke_thumb_start(y), g.invoke_thumb_end(y, height))
    };
    let brackets = |(top, bottom): (f32, f32), m: &koopagit_dialogs::RulerMark| {
        top <= m.start && m.start + m.len <= bottom
    };

    // At the first change the box sits on its mark.
    let t = thumb();
    assert!(brackets(t, &marks[0]), "{t:?} around {:?}", marks[0]);
    assert!(!brackets(t, &marks[1]));

    // At the late change too, though it is near the middle of the shown rows.
    assert!(pane.next_change());
    assert_eq!(g.get_current(), 190);
    let t = thumb();
    assert!(brackets(t, &marks[1]), "{t:?} around {:?}", marks[1]);
    assert!(t.0 > marks[0].start + marks[0].len);
    assert!(t.1 - t.0 < 0.05, "the box covers only the rows in view");

    // A fold bar at the top spans the lines it hides.
    g.set_scroll_y(-9.0 * g.get_row_height());
    assert_eq!(g.invoke_thumb_start(g.get_scroll_y()), 9.0 / 200.0);
    assert_eq!(g.invoke_ruler_fraction(9, true), 187.0 / 200.0);
}

#[test]
fn pane_toolbar_options_add_to_the_dialog_options() {
    use koopagit_core::diff::{DiffOptions, Whitespace};
    use koopagit_dialogs::diffpane::pane_options;
    use koopagit_dialogs::{DiffPane, DiffViewer};
    init();
    let dlg = DiffViewer::new().unwrap();
    let g = dlg.global::<DiffPane>();
    let base = DiffOptions {
        ignore_eol: true,
        ..DiffOptions::default()
    };
    assert_eq!(pane_options(&dlg, base), base);
    g.set_whitespace(1);
    g.set_ignore_case(true);
    let o = pane_options(&dlg, base);
    assert_eq!(
        (o.whitespace, o.ignore_case, o.ignore_eol),
        (Whitespace::IgnoreChanges, true, true)
    );
    // The dialog's stronger choice stays.
    let all = DiffOptions {
        whitespace: Whitespace::IgnoreAll,
        ..base
    };
    assert_eq!(pane_options(&dlg, all).whitespace, Whitespace::IgnoreAll);
}
