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
    let d = std::sync::Arc::new(two_block_diff());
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
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    let g = dlg.global::<DiffPane>();
    let pair = |id: &str| RevPair {
        base: Side::EmptyTree,
        target: Side::Commit(id.into()),
        note: None,
    };
    let d = std::sync::Arc::new(two_block_diff());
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
fn f7_in_a_file_list_is_offered_to_the_dialog() {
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
    press(w, K::F7);
    assert_eq!(*steps.borrow(), [(1, 1)]);
    assert_eq!(dlg.get_current_row(), -1, "the row stays");
    shift(w, K::F7);
    assert_eq!(*steps.borrow(), [(1, 1), (1, -1)]);
    assert_eq!(dlg.get_current_row(), -1, "the row stays");
    // Ctrl+F7 and Alt+F7 are not offered.
    ctrl(w, K::F7);
    alt(w, K::F7);
    assert_eq!(steps.borrow().len(), 2);
    // Declined: F7 moves no row, and the arrows still do.
    accept.set(false);
    press(w, K::F7);
    assert_eq!(*steps.borrow().last().unwrap(), (1, 1));
    assert_eq!(dlg.get_current_row(), -1);
    press(w, K::DownArrow);
    assert_eq!(dlg.get_current_row(), 1);
}

#[test]
fn f7_in_the_log_lists_steps_the_change() {
    use koopagit_dialogs::{FileListBridge, LogDialog, LogRow};
    use std::cell::RefCell;
    use std::rc::Rc;
    init();
    let dlg = LogDialog::new().unwrap();
    dlg.set_rows(slint::ModelRc::new(slint::VecModel::from(vec![
        LogRow::default();
        3
    ])));
    dlg.set_files(file_rows(3));
    let commit_steps = Rc::new(RefCell::new(Vec::new()));
    {
        let steps = commit_steps.clone();
        dlg.on_change_step(move |step| steps.borrow_mut().push(step));
    }
    let file_steps = Rc::new(RefCell::new(Vec::new()));
    {
        let steps = file_steps.clone();
        dlg.global::<FileListBridge>()
            .on_change_step(move |list, step| {
                steps.borrow_mut().push((list, step));
                true
            });
    }
    dlg.global::<FileListBridge>()
        .on_key(|_, code, _| if code == 1 { 1 } else { 0 });
    dlg.show().unwrap();
    settle();
    let w = dlg.window();
    // The commit list has the focus when the dialog opens.
    press(w, K::F7);
    shift(w, K::F7);
    assert_eq!(*commit_steps.borrow(), [1, -1]);
    ctrl(w, K::F7);
    alt(w, K::F7);
    assert_eq!(
        commit_steps.borrow().len(),
        2,
        "Ctrl+F7 and Alt+F7 are not taken"
    );
    assert!(file_steps.borrow().is_empty());
    // Back from the pane, the file list has the focus.
    press(w, K::F6);
    press(w, K::Escape);
    press(w, K::F7);
    shift(w, K::F7);
    assert_eq!(*file_steps.borrow(), [(1, 1), (1, -1)]);
    assert_eq!(commit_steps.borrow().len(), 2);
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
        std::sync::Arc::new(file_diff(&old, &new, &Default::default())),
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
        std::sync::Arc::new(file_diff(&old, &new, &Default::default())),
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
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    dlg.show().unwrap();
    dlg.window()
        .set_size(slint::LogicalSize::new(1000.0, 600.0));
    let d = std::sync::Arc::new(one_change_in_41_lines());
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
    pane.set_highlight(Highlight {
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
    pane.set(std::sync::Arc::new(d), "l", "r");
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
    // The pane's tab size (`TortoiseGitMerge\TabSize`) comes along.
    g.set_tab_size(8);
    assert_eq!(pane_options(&dlg, base).tab_size, 8);
}

/// 200 lines; lines 5 and 190 changed; line 100 is 400 'x'.
fn long_file() -> (String, koopagit_core::diffload::FileDiff) {
    use koopagit_core::diffload::{Content, file_diff};
    let old: String = (0..200)
        .map(|i| match i {
            100 => format!("{}\n", "x".repeat(400)),
            _ => format!("line {i}\n"),
        })
        .collect();
    let new = old
        .replace("line 5\n", "line 5x\n")
        .replace("line 190\n", "line 190x\n");
    let d = file_diff(
        &Content::Text(old.clone()),
        &Content::Text(new),
        &Default::default(),
    );
    (old, d)
}

fn key(g: &koopagit_dialogs::DiffPane, side: i32, k: K, shift: bool, ctrl: bool) -> bool {
    g.invoke_pane_key(side, k.into(), shift, ctrl, false)
}

/// Runs the change handlers, as the event loop would (the pane reports its
/// list's size to `DiffPane` from them).
fn settle() {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::ZERO);
}

#[test]
fn pane_keys_move_the_caret_and_the_view_follows() {
    use koopagit_dialogs::diffcaret::{Pos, page_rows};
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, DiffViewer};
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    dlg.show().unwrap();
    dlg.window()
        .set_size(slint::LogicalSize::new(1000.0, 600.0));
    settle();
    let (old, d) = long_file();
    pane.set(std::sync::Arc::new(d), "l", "r");
    // Whole file: list row = diff row.
    pane.set_whole_file(true);
    let g = dlg.global::<DiffPane>();
    let at = |row, ch| Pos { row, ch };
    assert_eq!(pane.caret(0).pos, at(5, 0));
    assert_eq!(pane.caret(1).pos, at(5, 0));
    let caret = || (g.get_caret_row(), g.get_caret_col());
    let (rh, vh, tw) = (g.get_row_height(), g.get_view_height(), g.get_text_width());
    assert!(
        vh > 10.0 * rh && tw > 100.0,
        "the list's size is known: {vh} {tw}"
    );

    assert!(key(&g, 0, K::DownArrow, false, false));
    assert_eq!(caret(), (6, 0));
    assert_eq!(g.get_caret_side(), 0);
    assert!(key(&g, 0, K::End, false, false));
    assert_eq!(caret(), (6, 6));

    // Ctrl+End / Ctrl+Home: the last and first rows, scrolled into view.
    key(&g, 0, K::End, false, true);
    assert_eq!(g.get_caret_row(), 199);
    assert!(-g.get_scroll_y() + vh >= 200.0 * rh - 0.5);
    key(&g, 0, K::Home, false, true);
    assert_eq!(caret(), (0, 0));
    assert_eq!(g.get_scroll_y(), 0.0);

    // The long line: End scrolls sideways to the caret, Home back.
    for _ in 0..100 {
        key(&g, 0, K::DownArrow, false, false);
    }
    key(&g, 0, K::End, false, false);
    assert_eq!(caret(), (100, 400));
    let (h, cw) = (g.get_h_offset(), g.get_char_width());
    assert!(h > 0.0);
    assert!(400.0 * cw - h <= tw, "caret in view: {h} {cw} {tw}");
    key(&g, 0, K::Home, false, false);
    assert_eq!(caret(), (100, 0));
    assert_eq!(g.get_h_offset(), 0.0);

    key(&g, 0, K::PageDown, false, false);
    let row = 100 + page_rows(vh, rh) as i32;
    assert_eq!(g.get_caret_row(), row);

    // Shift extends a selection.
    key(&g, 0, K::UpArrow, true, false);
    assert_eq!(g.get_sel_start_row(), g.get_caret_row());
    assert_eq!(g.get_sel_end_row(), g.get_caret_row() + 1);

    // Ctrl+Down in the pane: the next change, caret on it, no selection.
    key(&g, 0, K::DownArrow, false, true);
    assert_eq!(g.get_current(), 190);
    assert_eq!(pane.caret(0).pos, at(190, 0));
    assert_eq!(pane.caret(0).selection(), None);
    assert_eq!(caret(), (190, 0));
    // The toolbar moves the view only.
    g.invoke_previous_change();
    assert_eq!(g.get_current(), 5);
    assert_eq!(pane.caret(0).pos.row, 190);
    assert_eq!(g.get_caret_row(), 190);

    // Ctrl+A selects the whole side; its text is the file's.
    assert!(g.invoke_pane_key(0, "a".into(), false, true, false));
    assert_eq!(pane.selection_text().as_deref(), old.strip_suffix('\n'));
}

#[test]
fn enter_opens_a_fold_bar_and_rediffs_keep_the_caret() {
    use koopagit_core::diffload::{Content, file_diff};
    use koopagit_dialogs::diffcaret::Pos;
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, DiffViewer};
    use slint::Model;
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    let g = dlg.global::<DiffPane>();
    pane.set(std::sync::Arc::new(one_change_in_41_lines()), "l", "r");
    // Fold(0, 7), rows 7..=13, Fold(14, 27): the change is list row 4.
    assert_eq!(g.get_caret_row(), 4);
    for _ in 0..4 {
        key(&g, 0, K::UpArrow, false, false);
    }
    assert_eq!(g.get_caret_row(), 0);
    assert_eq!(pane.caret(0).pos, Pos { row: 0, ch: 0 });

    // Enter on the fold bar opens it; the caret stays on its first row.
    assert!(key(&g, 0, K::Return, false, false));
    assert_eq!(g.get_rows().row_count(), 15);
    assert_eq!(g.get_caret_row(), 0);
    assert_eq!(g.get_rows().row_data(0).unwrap().lno.as_str(), "1");
    // Enter elsewhere does nothing.
    assert!(key(&g, 0, K::Return, false, false));
    assert_eq!(g.get_rows().row_count(), 15);

    // A shorter diff of the same file: the caret is clamped into it.
    key(&g, 0, K::DownArrow, false, false);
    key(&g, 0, K::DownArrow, false, false);
    let short = file_diff(
        &Content::Text("a\n".into()),
        &Content::Text("a\n".into()),
        &Default::default(),
    );
    pane.replace(std::sync::Arc::new(short));
    assert_eq!(pane.caret(0).pos.row, 0);
    assert_eq!(g.get_caret_row(), 0);

    // Another file starts at its first change.
    pane.set(std::sync::Arc::new(one_change_in_41_lines()), "l", "r");
    assert_eq!(pane.caret(0).pos, Pos { row: 10, ch: 0 });

    // An empty pane leaves the movement keys to the window (KoopaGitMerge
    // scrolls with them) but takes Ctrl+C, Ctrl+A and Enter, doing nothing,
    // so the Log's Ctrl+C does not copy commits from inside the pane.
    pane.clear();
    assert_eq!(g.get_caret_row(), -1);
    assert!(!key(&g, 0, K::DownArrow, false, false));
    assert!(g.invoke_pane_key(0, "c".into(), false, true, false));
    assert!(g.invoke_pane_key(0, "a".into(), false, true, false));
    assert!(key(&g, 0, K::Return, false, false));
    assert_eq!(pane.selection_text(), None);

    // So does a placeholder.
    let binary = file_diff(&Content::Binary, &Content::Binary, &Default::default());
    assert!(binary.placeholder.is_some());
    pane.set(std::sync::Arc::new(binary), "l", "r");
    assert_eq!(g.get_caret_row(), -1);
    assert!(!key(&g, 0, K::DownArrow, false, false));
    assert!(g.invoke_pane_key(0, "c".into(), false, true, false));
    assert!(key(&g, 0, K::Insert, false, true));
    assert!(g.invoke_pane_key(0, "a".into(), false, true, false));
    assert_eq!(g.get_caret_row(), -1);
    assert_eq!(pane.selection_text(), None);
}

#[test]
fn tab_reaches_both_sides_and_real_keys_follow_focus() {
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, DiffViewer};
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    let d = std::sync::Arc::new(two_block_diff());
    let first = d.blocks[0] as i32;
    pane.set(d, "l", "r");
    dlg.show().unwrap();
    let w = dlg.window();
    let g = dlg.global::<DiffPane>();
    for _ in 0..6 {
        if g.get_focus_side() == 0 {
            break;
        }
        press(w, K::Tab);
    }
    assert_eq!(g.get_focus_side(), 0, "Tab reaches the left side");
    assert_eq!(g.get_caret_side(), 0);
    press(w, K::DownArrow);
    assert_eq!(g.get_caret_row(), first + 1);
    let left = pane.caret(0);

    press(w, K::Tab);
    assert_eq!(g.get_focus_side(), 1, "then the right side");
    assert_eq!(g.get_caret_side(), 1);
    assert_eq!(g.get_caret_row(), first, "the right caret is drawn");
    assert_eq!(pane.caret(0), left);
}

#[test]
fn keys_a_side_takes_are_not_seen_by_the_window() {
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, DiffViewer};
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    let (next, on_next) = counter();
    dlg.on_next_difference(on_next);
    let (_, d) = long_file();
    pane.set(std::sync::Arc::new(d), "l", "r");
    pane.set_whole_file(true);
    dlg.show().unwrap();
    dlg.window()
        .set_size(slint::LogicalSize::new(1000.0, 600.0));
    settle();
    let w = dlg.window();
    let g = dlg.global::<DiffPane>();
    while g.get_focus_side() != 1 {
        press(w, K::Tab);
    }
    let y = g.get_scroll_y();
    // End goes to the end of the caret's row; the window's End (released
    // after the press) would scroll to the bottom.
    press(w, K::End);
    assert_eq!((g.get_caret_row(), g.get_caret_col()), (5, 7));
    assert_eq!(g.get_scroll_y(), y);
    // Keys the pane leaves alone still reach the window.
    press(w, K::F11);
    assert_eq!(next.get(), 1);
    // F7 is taken by the focused side: the window's handler never runs, so
    // the caret steps one change, not two.
    press(w, K::F7);
    assert_eq!(next.get(), 1);
}

#[test]
fn refolds_tabs_and_crlf_keep_the_caret_right() {
    use koopagit_core::diffload::{Content, file_diff};
    use koopagit_dialogs::diffcaret::Pos;
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, DiffViewer};
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    let g = dlg.global::<DiffPane>();
    pane.set(std::sync::Arc::new(one_change_in_41_lines()), "l", "r");
    pane.set_whole_file(true);
    for _ in 0..8 {
        key(&g, 0, K::UpArrow, false, false);
    }
    assert_eq!(pane.caret(0).pos, Pos { row: 2, ch: 0 });
    // Folding hides the caret's row: it is drawn on the bar.
    pane.set_whole_file(false);
    assert_eq!((g.get_caret_row(), g.get_caret_col()), (0, 0));
    // The bar is highlighted instead of a text caret drawn on it.
    assert!(g.get_caret_on_fold());
    assert!(key(&g, 0, K::DownArrow, false, false));
    assert_eq!(g.get_caret_row(), 1);
    assert!(!g.get_caret_on_fold());

    // Placing a side's caret makes it the drawn one.
    assert_eq!(g.get_caret_side(), 0);
    pane.set_caret_row(1, 10);
    assert_eq!(g.get_caret_side(), 1);
    assert_eq!(pane.caret(1).pos, Pos { row: 10, ch: 0 });
    assert_eq!(g.get_caret_row(), 4);

    // A tab and æ: one step each, drawn at display columns; copy gives the
    // raw text without the \r.
    let d = file_diff(
        &Content::Text("\tæy\r\nold\r\n".into()),
        &Content::Text("\tæy\r\nnew\r\n".into()),
        &Default::default(),
    );
    pane.set(std::sync::Arc::new(d), "l", "r");
    key(&g, 1, K::UpArrow, false, false);
    key(&g, 1, K::End, false, false);
    assert_eq!(pane.caret(1).pos, Pos { row: 0, ch: 3 });
    assert_eq!(g.get_caret_col(), 6);
    key(&g, 1, K::LeftArrow, true, false);
    key(&g, 1, K::LeftArrow, true, false);
    assert_eq!((g.get_sel_start_col(), g.get_sel_end_col()), (4, 6));
    key(&g, 1, K::Home, true, true);
    assert_eq!(pane.selection_text().as_deref(), Some("\tæy"));
}

#[test]
fn a_recreated_pane_forgets_focus_and_takes_pending_requests() {
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, LogDialog};
    init();
    // The Log creates its pane with `if root.diff-visible:`.
    let dlg = LogDialog::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    pane.set(std::sync::Arc::new(two_block_diff()), "l", "r");
    dlg.show().unwrap();
    settle();
    let g = dlg.global::<DiffPane>();
    g.set_focus_request(1);
    settle();
    assert_eq!((g.get_focus_side(), g.get_focus_request()), (1, -1));
    // Hidden and shown again: no side has focus any more.
    dlg.set_diff_visible(false);
    settle();
    dlg.set_diff_visible(true);
    settle();
    assert_eq!(g.get_focus_side(), -1);
    // A request made while the pane is hidden is taken when it comes back.
    dlg.set_diff_visible(false);
    settle();
    g.set_focus_request(0);
    settle();
    dlg.set_diff_visible(true);
    settle();
    assert_eq!((g.get_focus_side(), g.get_focus_request()), (0, -1));
    press(dlg.window(), K::DownArrow);
    assert_eq!(pane.caret(0).pos.row, two_block_diff().blocks[0] + 1);
}

#[test]
fn mouse_places_extends_and_selects_words() {
    use koopagit_dialogs::diffcaret::Pos;
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, DiffViewer};
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    dlg.show().unwrap();
    dlg.window()
        .set_size(slint::LogicalSize::new(1000.0, 600.0));
    settle();
    pane.set(std::sync::Arc::new(two_block_diff()), "l", "r");
    let g = dlg.global::<DiffPane>();
    let w = dlg.window();
    let at = |row, ch| Pos { row, ch };
    let (tx, cw) = (g.get_text_x(), g.get_char_width());
    let left = PointerEventButton::Left;
    // The y of the first row probe whose click puts the caret on `row`.
    let row_y = |row: i32| -> f32 {
        (0..300)
            .step_by(2)
            .map(|y| y as f32)
            .find(|&y| {
                click(w, tx + 5.0, y, left);
                g.get_caret_row() == row
            })
            .unwrap_or_else(|| panic!("no y reaches row {row}"))
    };
    let (y0, y1, y2, y3) = (row_y(0), row_y(1), row_y(2), row_y(3));
    let x = |col: f32| tx + col * cw + 1.0;

    // A click places the caret; real keys then move it.
    click(w, x(2.0), y1, left);
    assert_eq!(g.get_focus_side(), 0);
    assert_eq!(pane.caret(0).pos, at(1, 2));
    assert_eq!(pane.caret(0).selection(), None);
    press(w, K::RightArrow);
    assert_eq!(pane.caret(0).pos, at(1, 3));

    // Shift+click extends from the anchor.
    w.dispatch_event(WindowEvent::KeyPressed {
        text: K::Shift.into(),
    });
    click(w, x(0.0), y3, left);
    w.dispatch_event(WindowEvent::KeyReleased {
        text: K::Shift.into(),
    });
    let c = pane.caret(0);
    assert_eq!((c.anchor, c.pos), (at(1, 3), at(3, 0)));

    // A double-click selects the word.
    click(w, x(2.0), y1, left);
    click(w, x(2.0), y1, left);
    let c = pane.caret(0);
    assert_eq!((c.anchor, c.pos), (at(1, 0), at(1, 4)));

    // Dragging selects from the press to the pointer.
    drag(w, (x(0.0), y0), &[(x(1.0), y1), (x(4.0), y2)]);
    let c = pane.caret(0);
    assert_eq!((c.anchor, c.pos), (at(0, 0), at(2, 4)));

    // The right side takes focus and leaves the left caret alone.
    let before = pane.caret(0);
    let side = (g.get_text_x() + 500.0 + 5.0, y1);
    click(w, side.0, side.1, left);
    assert_eq!(g.get_focus_side(), 1);
    assert_eq!(pane.caret(0), before);

    // A right click moves no caret.
    let before = (pane.caret(0), pane.caret(1));
    click(w, x(1.0), y0, PointerEventButton::Right);
    assert_eq!((pane.caret(0), pane.caret(1)), before);
}

#[test]
fn mouse_click_on_a_fold_bar_opens_it_without_moving_focus() {
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, DiffViewer};
    use slint::Model;
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    dlg.show().unwrap();
    dlg.window()
        .set_size(slint::LogicalSize::new(1000.0, 600.0));
    settle();
    pane.set(std::sync::Arc::new(one_change_in_41_lines()), "l", "r");
    let g = dlg.global::<DiffPane>();
    let w = dlg.window();
    // Probe down from the top until the fold bar (the first list row) opens.
    g.set_scroll_y(0.0);
    let x = g.get_text_x() + 5.0;
    (0..300).step_by(2).any(|y| {
        click(w, x, y as f32, PointerEventButton::Left);
        g.get_rows().row_count() == 15
    });
    assert_eq!(g.get_rows().row_count(), 15, "the top fold opened");
    assert_eq!(g.get_focus_side(), -1);
}

#[test]
fn compare_keys_move_between_list_and_pane_and_switch_files() {
    use koopagit_dialogs::{DiffPane, FileDiffDialog, FileListBridge};
    use std::cell::RefCell;
    use std::rc::Rc;
    init();
    let dlg = FileDiffDialog::new().unwrap();
    dlg.set_rows(file_rows(3));
    let codes = Rc::new(RefCell::new(Vec::new()));
    {
        let codes = codes.clone();
        dlg.global::<FileListBridge>().on_key(move |_, code, _| {
            codes.borrow_mut().push(code);
            if code == 1 { 1 } else { 0 }
        });
    }
    let (closed, on_close) = counter();
    dlg.on_close_dialog(on_close);
    dlg.show().unwrap();
    settle();
    let w = dlg.window();
    let g = dlg.global::<DiffPane>();
    chord(w, [K::Control, K::Shift], K::DownArrow);
    assert_eq!(*codes.borrow(), [1]);
    assert_eq!(dlg.get_current_row(), 1);
    press(w, K::F6);
    assert_eq!(g.get_focus_side(), 0);
    press(w, K::F6);
    assert_eq!(g.get_focus_side(), 1);
    press(w, K::F6);
    assert_eq!(g.get_focus_side(), -1);
    press(w, K::DownArrow);
    assert_eq!(*codes.borrow(), [1, 1]);
    shift(w, K::F6);
    assert_eq!(g.get_focus_side(), 1);
    shift(w, K::F6);
    assert_eq!(g.get_focus_side(), 0);
    shift(w, K::F6);
    assert_eq!(g.get_focus_side(), -1);
    ctrl(w, K::Tab);
    assert_eq!(g.get_focus_side(), 0);
    chord(w, [K::Control, K::Shift], K::DownArrow);
    assert_eq!(*codes.borrow(), [1, 1, 1]);
    assert_eq!(g.get_focus_side(), 0);
    press(w, K::Escape);
    assert_eq!(g.get_focus_side(), -1);
    assert_eq!(closed.get(), 0);
    press(w, K::Escape);
    assert_eq!(closed.get(), 1);
}

#[test]
fn log_pane_keys_stay_in_the_pane_and_ctrl_d_returns_to_the_list() {
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, FileListBridge, LogDialog};
    use std::cell::RefCell;
    use std::rc::Rc;
    init();
    let dlg = LogDialog::new().unwrap();
    dlg.set_files(file_rows(3));
    let codes = Rc::new(RefCell::new(Vec::new()));
    {
        let codes = codes.clone();
        dlg.global::<FileListBridge>().on_key(move |_, code, _| {
            codes.borrow_mut().push(code);
            if code == 1 { 1 } else { 0 }
        });
    }
    let (copied, on_copy) = counter();
    let (cancel, on_cancel) = counter();
    dlg.on_copy_selection(on_copy);
    dlg.on_cancel(on_cancel);
    let pane = DiffPaneModel::attach(&dlg);
    pane.set(std::sync::Arc::new(two_block_diff()), "l", "r");
    dlg.show().unwrap();
    settle();
    let w = dlg.window();
    let g = dlg.global::<DiffPane>();
    press(w, K::F6);
    assert_eq!(g.get_focus_side(), 0);
    ctrl(w, "c");
    ctrl(w, K::Insert);
    assert_eq!(copied.get(), 0);
    ctrl(w, "a");
    assert!(!codes.borrow().contains(&2));
    chord(w, [K::Control, K::Shift], K::DownArrow);
    assert!(codes.borrow().contains(&1));
    assert_eq!(g.get_focus_side(), 0);
    press(w, K::Escape);
    assert_eq!(g.get_focus_side(), -1);
    assert_eq!(cancel.get(), 0);
    press(w, K::F6);
    ctrl(w, "d");
    assert!(!dlg.get_diff_visible());
    let before = codes.borrow().iter().filter(|c| **c == 1).count();
    press(w, K::DownArrow);
    assert_eq!(
        codes.borrow().iter().filter(|c| **c == 1).count(),
        before + 1
    );
    press(w, K::Escape);
    assert_eq!(cancel.get(), 1);
}

/// 500 lines, line 3 changed.
fn five_hundred_lines() -> koopagit_core::diffload::FileDiff {
    use koopagit_core::diffload::{Content, file_diff};
    let old: String = (0..500).map(|i| format!("line {i}\n")).collect();
    let new = old.replace("line 3\n", "line 3x\n");
    file_diff(
        &Content::Text(old),
        &Content::Text(new),
        &Default::default(),
    )
}

/// Ctrl+End in a focused side, pressed and released through the window at
/// every height remainder: the caret's last row is fully in view and the
/// list is at its exact bottom, not on the row boundary Slint's ListView
/// snaps long jumps to.
fn ctrl_end_in_a_side_reaches_the_bottom(w: &slint::Window, g: &koopagit_dialogs::DiffPane) {
    for height in 700..718 {
        w.set_size(slint::LogicalSize::new(1100.0, height as f32));
        settle();
        ctrl(w, K::Home);
        ctrl(w, K::End);
        assert_eq!(g.get_caret_row(), 499, "window height {height}");
        let (rh, vh) = (g.get_row_height(), g.get_view_height());
        let bottom = (vh - 500.0 * rh).min(0.0);
        let y = g.get_scroll_y();
        assert!(
            (y - bottom).abs() < 0.01,
            "window height {height}: scroll-y {y}, bottom {bottom}"
        );
        assert!(-y + vh >= 500.0 * rh - 0.01, "window height {height}");
    }
}

#[test]
fn merge_ctrl_end_in_a_side_reaches_the_bottom_at_any_height() {
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, DiffViewer};
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    pane.set(std::sync::Arc::new(five_hundred_lines()), "l", "r");
    pane.set_whole_file(true);
    dlg.show().unwrap();
    settle();
    let g = dlg.global::<DiffPane>();
    assert_eq!(g.get_focus_side(), 1);
    ctrl_end_in_a_side_reaches_the_bottom(dlg.window(), &g);
}

#[test]
fn compare_ctrl_end_in_a_side_reaches_the_bottom_at_any_height() {
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, FileDiffDialog};
    init();
    let dlg = FileDiffDialog::new().unwrap();
    dlg.set_rows(file_rows(3));
    let pane = DiffPaneModel::attach(&dlg);
    pane.set(std::sync::Arc::new(five_hundred_lines()), "l", "r");
    pane.set_whole_file(true);
    dlg.show().unwrap();
    settle();
    let w = dlg.window();
    let g = dlg.global::<DiffPane>();
    press(w, K::F6);
    assert_eq!(g.get_focus_side(), 0);
    ctrl_end_in_a_side_reaches_the_bottom(w, &g);
}

/// A placeholder or empty pane with a side focused: Ctrl+C / Ctrl+Insert
/// stay in the pane (copy nothing) instead of copying the Log's commits, and
/// Ctrl+A selects no files.
#[test]
fn log_placeholder_pane_keeps_copy_and_select_all() {
    use koopagit_core::diffload::{Content, file_diff};
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, FileListBridge, LogDialog};
    use std::cell::RefCell;
    use std::rc::Rc;
    init();
    let dlg = LogDialog::new().unwrap();
    dlg.set_files(file_rows(3));
    let codes = Rc::new(RefCell::new(Vec::new()));
    {
        let codes = codes.clone();
        dlg.global::<FileListBridge>().on_key(move |_, code, _| {
            codes.borrow_mut().push(code);
            if code == 1 { 1 } else { 0 }
        });
    }
    let (copied, on_copy) = counter();
    dlg.on_copy_selection(on_copy);
    let pane = DiffPaneModel::attach(&dlg);
    let binary = file_diff(&Content::Binary, &Content::Binary, &Default::default());
    assert!(binary.placeholder.is_some());
    pane.set(std::sync::Arc::new(binary), "l", "r");
    dlg.show().unwrap();
    settle();
    let w = dlg.window();
    let g = dlg.global::<DiffPane>();
    press(w, K::F6);
    assert_eq!(g.get_focus_side(), 0);
    ctrl(w, "c");
    ctrl(w, K::Insert);
    assert_eq!(copied.get(), 0, "no commits copied from a placeholder");
    ctrl(w, "a");
    assert!(
        !codes.borrow().contains(&2),
        "no select-all in the file list"
    );
    // After `clear`, reached by Tab from the left side.
    pane.clear();
    press(w, K::Tab);
    assert_eq!(g.get_focus_side(), 1);
    ctrl(w, "c");
    ctrl(w, K::Insert);
    assert_eq!(copied.get(), 0, "no commits copied from an empty pane");
    ctrl(w, "a");
    assert!(!codes.borrow().contains(&2));
    assert_eq!(pane.selection_text(), None);
}

/// 60 lines; blocks at rows 10, 20, 30, 40..=42 and 50 (whole file).
fn five_blocks() -> koopagit_core::diffload::FileDiff {
    use koopagit_core::diffload::{Content, file_diff};
    let old: String = (0..60).map(|i| format!("line {i}\n")).collect();
    let new: String = (0..60)
        .map(|i| match i {
            10 | 20 | 30 | 40 | 41 | 42 | 50 => format!("line {i}x\n"),
            _ => format!("line {i}\n"),
        })
        .collect();
    let d = file_diff(
        &Content::Text(old),
        &Content::Text(new),
        &Default::default(),
    );
    assert_eq!(d.blocks, [10, 20, 30, 40, 50]);
    d
}

/// Ctrl+Down / Ctrl+Up in a side go to the change after / before the
/// caret (upstream's SelectNextBlock starts from the caret's line), not
/// after `current`; the toolbar keeps walking from `current`.
#[test]
fn ctrl_up_down_in_a_side_start_from_the_caret() {
    use koopagit_dialogs::diffcaret::Pos;
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, DiffViewer};
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    dlg.show().unwrap();
    dlg.window()
        .set_size(slint::LogicalSize::new(1000.0, 600.0));
    settle();
    pane.set(std::sync::Arc::new(five_blocks()), "l", "r");
    pane.set_whole_file(true);
    let g = dlg.global::<DiffPane>();
    let at = |row| Pos { row, ch: 0 };
    assert_eq!((g.get_current(), pane.caret(0).pos), (10, at(10)));
    // Past the changes at 10 and 20.
    for _ in 0..15 {
        key(&g, 0, K::DownArrow, false, false);
    }
    key(&g, 0, K::RightArrow, true, false);
    assert_eq!(pane.caret(0).pos, Pos { row: 25, ch: 1 });
    assert!(key(&g, 0, K::DownArrow, false, true));
    assert_eq!((g.get_current(), pane.caret(0).pos), (30, at(30)));
    assert_eq!(pane.caret(0).selection(), None);
    // On an unchanged row: the change before it.
    for _ in 0..5 {
        key(&g, 0, K::DownArrow, false, false);
    }
    assert!(key(&g, 0, K::UpArrow, false, true));
    assert_eq!((g.get_current(), pane.caret(0).pos), (30, at(30)));
    // Inside a change: Ctrl+Down the next one, Ctrl+Up the one before the
    // change the caret is in.
    for _ in 0..11 {
        key(&g, 0, K::DownArrow, false, false);
    }
    assert_eq!(pane.caret(0).pos.row, 41);
    key(&g, 0, K::UpArrow, false, true);
    assert_eq!((g.get_current(), pane.caret(0).pos), (30, at(30)));
    for _ in 0..11 {
        key(&g, 0, K::DownArrow, false, false);
    }
    key(&g, 0, K::DownArrow, false, true);
    assert_eq!((g.get_current(), pane.caret(0).pos), (50, at(50)));
    // No change after the caret: nothing moves.
    for _ in 0..5 {
        key(&g, 0, K::DownArrow, false, false);
    }
    assert!(key(&g, 0, K::DownArrow, false, true));
    assert_eq!((g.get_current(), pane.caret(0).pos), (50, at(55)));
    // The toolbar walks from `current` and leaves the caret.
    g.invoke_previous_change();
    assert_eq!((g.get_current(), pane.caret(0).pos), (40, at(55)));
    // No change before the caret: nothing moves.
    key(&g, 0, K::Home, false, true);
    assert!(key(&g, 0, K::UpArrow, false, true));
    assert_eq!((g.get_current(), pane.caret(0).pos), (40, at(0)));
    // The other side's caret is its own.
    key(&g, 1, K::DownArrow, false, true);
    assert_eq!((g.get_current(), pane.caret(1).pos), (20, at(20)));
}

/// With `five_blocks()` shown in `dlg` and a side focused, F7 / Shift+F7 move
/// the caret and `current` to the change after / before the caret (not after
/// `current`), as Ctrl+Down / Ctrl+Up do. Ctrl+F7 and Alt+F7 are not taken.
fn f7_in_a_focused_side_starts_from_the_caret<C>(dlg: &C)
where
    C: ComponentHandle + 'static,
    for<'a> koopagit_dialogs::DiffPane<'a>: slint::Global<'a, C>,
{
    use koopagit_dialogs::DiffPane;
    use koopagit_dialogs::diffcaret::Pos;
    use koopagit_dialogs::diffpane::DiffPaneModel;
    let pane = DiffPaneModel::attach(dlg);
    dlg.show().unwrap();
    dlg.window()
        .set_size(slint::LogicalSize::new(1100.0, 700.0));
    settle();
    pane.set(std::sync::Arc::new(five_blocks()), "l", "r");
    pane.set_whole_file(true);
    let w = dlg.window();
    let g = dlg.global::<DiffPane>();
    press(w, K::F6);
    assert_eq!(g.get_focus_side(), 0, "the left side has focus");
    let at = |row| Pos { row, ch: 0 };
    assert_eq!((g.get_current(), pane.caret(0).pos), (10, at(10)));
    // Between the changes at 20 and 30.
    pane.set_caret_row(0, 25);
    press(w, K::F7);
    assert_eq!((g.get_current(), pane.caret(0).pos), (30, at(30)));
    // Shift+F7 from between 30 and 40: the change before the caret.
    pane.set_caret_row(0, 35);
    shift(w, K::F7);
    assert_eq!((g.get_current(), pane.caret(0).pos), (30, at(30)));
    // Not taken with Ctrl or Alt.
    pane.set_caret_row(0, 25);
    ctrl(w, K::F7);
    alt(w, K::F7);
    assert_eq!((g.get_current(), pane.caret(0).pos), (30, at(25)));
}

#[test]
fn f7_in_a_log_side_starts_from_the_caret() {
    init();
    let dlg = koopagit_dialogs::LogDialog::new().unwrap();
    f7_in_a_focused_side_starts_from_the_caret(&dlg);
}

#[test]
fn f7_in_a_compare_revisions_side_starts_from_the_caret() {
    init();
    let dlg = koopagit_dialogs::FileDiffDialog::new().unwrap();
    f7_in_a_focused_side_starts_from_the_caret(&dlg);
}

/// Every glyph of the bundled Cascadia Code advances 1200 units of a
/// 2048-unit em, so one column is `size * 1200 / 2048` px.
const CASCADIA_ADVANCE_EM: f32 = 1200.0 / 2048.0;

/// The most the width of one column may be off: under half a pixel over the
/// 4096 columns of a line that is drawn whole.
const CHAR_WIDTH_TOLERANCE: f32 = 0.5 / 4096.0;

#[test]
fn diff_pane_char_width_matches_the_font_at_any_size() {
    use koopagit_dialogs::{DiffPane, DiffViewer};
    init();
    let dlg = DiffViewer::new().unwrap();
    dlg.show().unwrap();
    settle();
    let g = dlg.global::<DiffPane>();
    for size in [10.0, 13.0, 17.0, 24.0] {
        g.set_font_size(size);
        settle();
        let want = size * CASCADIA_ADVANCE_EM;
        let got = g.get_char_width();
        assert!(
            (got - want).abs() <= CHAR_WIDTH_TOLERANCE,
            "{size} px: char-width {got}, the font's advance {want}"
        );
    }
}

#[test]
fn patch_pane_char_width_matches_the_font_at_any_size() {
    use koopagit_dialogs::{CommitDialog, PatchPane};
    init();
    let dlg = CommitDialog::new().unwrap();
    dlg.set_patch_visible(true);
    dlg.show().unwrap();
    settle();
    let g = dlg.global::<PatchPane>();
    for size in [13.0, 17.0] {
        g.set_font_size(size);
        settle();
        let want = size * CASCADIA_ADVANCE_EM;
        let got = g.get_char_width();
        assert!(
            (got - want).abs() <= CHAR_WIDTH_TOLERANCE,
            "{size} px: char-width {got}, the font's advance {want}"
        );
    }
}

#[test]
fn a_click_far_along_a_long_line_lands_on_the_column_under_it() {
    use koopagit_core::diffload::{Content, file_diff};
    use koopagit_dialogs::diffcaret::Pos;
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use koopagit_dialogs::{DiffPane, DiffViewer};
    init();
    let long = |tail: &str| format!("{}{tail}\n", "a".repeat(3000));
    let diff = file_diff(
        &Content::Text(format!("first\n{}", long("L"))),
        &Content::Text(format!("first\n{}", long("R"))),
        &Default::default(),
    );
    for size in [13.0f32, 17.0] {
        let dlg = DiffViewer::new().unwrap();
        let pane = DiffPaneModel::attach(&dlg);
        dlg.global::<DiffPane>().set_font_size(size);
        dlg.show().unwrap();
        dlg.window()
            .set_size(slint::LogicalSize::new(1000.0, 600.0));
        settle();
        pane.set(std::sync::Arc::new(diff.clone()), "l", "r");
        settle();
        let g = dlg.global::<DiffPane>();
        let w = dlg.window();
        let advance = size * CASCADIA_ADVANCE_EM;
        let col = 2990.0f32;
        // The pane starts with the caret on the first change (row 1): move
        // it away, so a probe click can tell that it reached the line.
        pane.set_caret_row(0, 0);
        // Scroll so the column is near the middle of the side.
        g.set_h_offset(col * advance - 150.0);
        settle();
        let h = g.get_h_offset();
        let x = g.get_text_x() + col * advance - h + 1.0;
        // The y of a probe that reaches the long line (row 1).
        (0..300)
            .step_by(2)
            .map(|y| y as f32)
            .find(|&y| {
                click(w, x, y, PointerEventButton::Left);
                g.get_caret_row() == 1
            })
            .expect("a y reaches the long line");
        // The probe click that reached the line is the click under test (a
        // second one at the same place would be a double-click).
        assert_eq!(
            pane.caret(0).pos,
            Pos { row: 1, ch: 2990 },
            "{size} px: clicked at x {x}, h-offset {h}, char-width {}",
            g.get_char_width()
        );
    }
}
