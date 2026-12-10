//! Keyboard parity for the viewer windows: KoopaGitMerge (two-pane diff and
//! conflict editor), KoopaGitUDiff and KoopaGitBlame
//! (docs/spec/spec-keyboard.md §4).

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::*;
use koopagit_dialogs::*;
use slint::platform::PointerEventButton;
use slint::{ComponentHandle, ModelRc, VecModel};

fn sized(win: &slint::Window) {
    win.set_size(slint::LogicalSize::new(1100.0, 700.0));
}

#[test]
fn merge_difference_keys_match_upstream() {
    init();
    let dlg = DiffViewer::new().unwrap();
    let (next, on_next) = counter();
    let (prev, on_prev) = counter();
    dlg.on_next_difference(on_next);
    dlg.on_previous_difference(on_prev);
    dlg.show().unwrap();
    let w = dlg.window();
    press(w, K::F7);
    press(w, K::F11);
    ctrl(w, K::DownArrow);
    alt(w, K::DownArrow);
    assert_eq!((next.get(), prev.get()), (4, 0));
    shift(w, K::F7);
    shift(w, K::F11);
    ctrl(w, K::F11);
    ctrl(w, K::UpArrow);
    alt(w, K::UpArrow);
    assert_eq!((next.get(), prev.get()), (4, 5));
    // F8/Shift+F8 are next/previous *conflict*: nothing in a two-pane diff.
    press(w, K::F8);
    shift(w, K::F8);
    assert_eq!((next.get(), prev.get()), (4, 5));
}

#[test]
fn merge_exit_save_and_use_left_block() {
    init();
    let dlg = DiffViewer::new().unwrap();
    let (closed, on_close) = counter();
    let (saved, on_save) = counter();
    let (used, on_use) = counter();
    dlg.on_close_viewer(on_close);
    dlg.on_save(on_save);
    dlg.on_use_left_block(on_use);
    dlg.show().unwrap();
    let w = dlg.window();
    press(w, K::Escape);
    ctrl(w, "q");
    ctrl(w, "w");
    assert_eq!(closed.get(), 3);
    ctrl(w, "s");
    assert_eq!(saved.get(), 0, "nothing to save");
    dlg.set_can_save(true);
    ctrl(w, "s");
    assert_eq!(saved.get(), 1);
    // With unsaved edits the exit keys still ask to close; the controller
    // shows the save question (CheckForSave).
    press(w, K::Escape);
    assert_eq!(closed.get(), 4);
    // Ctrl+Shift+S is Save As, which KoopaGit does not have.
    chord(w, [K::Control, K::Shift], "S");
    assert_eq!(saved.get(), 1);
    press(w, K::F12);
    alt(w, K::RightArrow);
    assert_eq!(used.get(), 2);
    // Shift+F12 / Ctrl+F10 (use my block) need the three-pane view.
    shift(w, K::F12);
    ctrl(w, K::F10);
    assert_eq!(used.get(), 2);
}

#[test]
fn merge_scroll_keys_move_the_view() {
    init();
    let dlg = DiffViewer::new().unwrap();
    let rows: Vec<DiffRow> = (0..500).map(|_| DiffRow::default()).collect();
    dlg.set_rows(ModelRc::new(VecModel::from(rows)));
    sized(dlg.window());
    dlg.show().unwrap();
    let w = dlg.window();
    press(w, K::DownArrow);
    let row = dlg.global::<DiffPane>().get_row_height();
    assert_eq!(dlg.get_scroll_y(), -row, "one row of the pane font");
    press(w, K::UpArrow);
    press(w, K::UpArrow);
    assert_eq!(dlg.get_scroll_y(), 0.0, "clamped at the top");
    press(w, K::PageDown);
    let page = -dlg.get_scroll_y();
    assert!(page > 100.0, "page down scrolls a screenful, got {page}");
    ctrl(w, K::End);
    let bottom = dlg.get_scroll_y();
    assert!(bottom < -8000.0, "Ctrl+End reaches the end, got {bottom}");
    press(w, K::DownArrow);
    assert_eq!(dlg.get_scroll_y(), bottom, "clamped at the bottom");
    press(w, K::Home);
    assert_eq!(dlg.get_scroll_y(), 0.0);
}

/// The pane toolbar's ↑/↓ buttons walk the changes like the keys do.
#[test]
fn merge_toolbar_buttons_step_through_changes() {
    init();
    let dlg = DiffViewer::new().unwrap();
    let (next, on_next) = counter();
    let (prev, on_prev) = counter();
    dlg.global::<DiffPane>().on_next_change(on_next);
    dlg.global::<DiffPane>().on_previous_change(on_prev);
    sized(dlg.window());
    dlg.show().unwrap();
    // The toolbar runs along the top of the 1100px-wide window; from the
    // right (6px padding, 24px buttons 4px apart): ⋯, ¶, ≡, ↓, ↑.
    let (y, button) = (15.0, |from_right: f32| {
        1100.0 - 6.0 - 12.0 - from_right * 28.0
    });
    click(dlg.window(), button(3.0), y, PointerEventButton::Left);
    assert_eq!((next.get(), prev.get()), (1, 0), "↓ is next change");
    click(dlg.window(), button(4.0), y, PointerEventButton::Left);
    assert_eq!((next.get(), prev.get()), (1, 1), "↑ is previous change");
    // The keys still go to the window's own callbacks.
    let (keys, on_key) = counter();
    dlg.on_next_difference(on_key);
    press(dlg.window(), K::F7);
    assert_eq!((keys.get(), next.get()), (1, 1));
}

/// Ctrl+End lands on the very bottom whatever the view height, not on the
/// row boundary Slint's ListView snaps long jumps to.
#[test]
fn merge_end_reaches_the_bottom_at_any_height() {
    init();
    let dlg = DiffViewer::new().unwrap();
    let rows: Vec<DiffRow> = (0..500).map(|_| DiffRow::default()).collect();
    dlg.set_rows(ModelRc::new(VecModel::from(rows)));
    dlg.show().unwrap();
    let w = dlg.window();
    for height in 700..718 {
        w.set_size(slint::LogicalSize::new(1100.0, height as f32));
        press(w, K::Home);
        ctrl(w, K::End);
        let bottom = dlg.get_scroll_y();
        press(w, K::DownArrow);
        assert_eq!(dlg.get_scroll_y(), bottom, "window height {height}");
    }
}

#[test]
fn conflict_editor_navigation_and_block_keys() {
    init();
    let dlg = ConflictViewer::new().unwrap();
    let (next, on_next) = counter();
    let (prev, on_prev) = counter();
    let chosen = Rc::new(RefCell::new(Vec::new()));
    dlg.on_next_conflict(on_next);
    dlg.on_previous_conflict(on_prev);
    {
        let chosen = chosen.clone();
        dlg.on_choose(move |b, which| chosen.borrow_mut().push((b, which)));
    }
    dlg.show().unwrap();
    let w = dlg.window();
    press(w, K::F8);
    press(w, K::F7);
    ctrl(w, K::DownArrow);
    assert_eq!((next.get(), prev.get()), (3, 0));
    shift(w, K::F8);
    shift(w, K::F7);
    alt(w, K::UpArrow);
    assert_eq!((next.get(), prev.get()), (3, 3));

    // No current block: the "use" keys do nothing.
    ctrl(w, K::F9);
    assert!(chosen.borrow().is_empty());
    dlg.set_current_block(1);
    ctrl(w, K::F9);
    shift(w, K::F12);
    ctrl(w, K::F10);
    chord(w, [K::Control, K::Shift], K::F9);
    chord(w, [K::Control, K::Shift], K::F10);
    assert_eq!(*chosen.borrow(), [(1, 2), (1, 1), (1, 1), (1, 4), (1, 3)]);
    // F12 (use left block) is disabled in the three-pane view upstream.
    press(w, K::F12);
    assert_eq!(chosen.borrow().len(), 5);
}

#[test]
fn conflict_editor_save_and_exit() {
    init();
    let dlg = ConflictViewer::new().unwrap();
    let (closed, on_close) = counter();
    let (saved, on_save) = counter();
    dlg.on_close_viewer(on_close);
    dlg.on_save(on_save);
    dlg.show().unwrap();
    let w = dlg.window();
    ctrl(w, "s");
    assert_eq!(saved.get(), 0, "unresolved conflicts");
    dlg.set_can_save(true);
    ctrl(w, "s");
    assert_eq!(saved.get(), 1);
    // A file KoopaGitMerge cannot write back: Save stays off, but Ctrl+S
    // reaches the controller so it can say why.
    dlg.set_can_save(false);
    dlg.set_read_only(true);
    ctrl(w, "s");
    assert_eq!(saved.get(), 2);
    press(w, K::Escape);
    ctrl(w, "q");
    ctrl(w, "w");
    assert_eq!(closed.get(), 3);
}

#[test]
fn udiff_exits_on_ctrl_w_and_escape() {
    init();
    let dlg = UDiffViewer::new().unwrap();
    let (closed, on_close) = counter();
    dlg.on_close_viewer(on_close);
    let lines: Vec<UDiffLine> = (0..300).map(|_| UDiffLine::default()).collect();
    dlg.set_lines(ModelRc::new(VecModel::from(lines)));
    sized(dlg.window());
    dlg.show().unwrap();
    let w = dlg.window();
    // Ctrl+Q is not bound in TortoiseUDiff.
    ctrl(w, "q");
    assert_eq!(closed.get(), 0);
    ctrl(w, "w");
    press(w, K::Escape);
    assert_eq!(closed.get(), 2);
}

#[test]
fn blame_keys_move_copy_and_exit() {
    init();
    let dlg = BlameViewer::new().unwrap();
    let rows: Vec<BlameRow> = (0..200).map(|_| BlameRow::default()).collect();
    dlg.set_rows(ModelRc::new(VecModel::from(rows)));
    let selected = Rc::new(RefCell::new(Vec::new()));
    {
        let selected = selected.clone();
        dlg.on_selected(move |i| selected.borrow_mut().push(i));
    }
    let (copied, on_copy) = counter();
    let (closed, on_close) = counter();
    dlg.on_copy(on_copy);
    dlg.on_close_viewer(on_close);
    sized(dlg.window());
    dlg.show().unwrap();
    let w = dlg.window();
    press(w, K::DownArrow);
    press(w, K::DownArrow);
    assert_eq!(dlg.get_current(), 1);
    press(w, K::UpArrow);
    assert_eq!(dlg.get_current(), 0);
    press(w, K::PageDown);
    assert!(dlg.get_current() > 10);
    ctrl(w, K::End);
    assert_eq!(dlg.get_current(), 199);
    press(w, K::Home);
    assert_eq!(dlg.get_current(), 0);
    assert_eq!(selected.borrow().last(), Some(&0));

    ctrl(w, "c");
    ctrl(w, K::Insert);
    assert_eq!(copied.get(), 2);
    // Ctrl+W is not bound in TortoiseGitBlame.
    ctrl(w, "w");
    assert_eq!(closed.get(), 0);
    press(w, K::Escape);
    ctrl(w, "q");
    assert_eq!(closed.get(), 2);
}

#[test]
fn blame_highlights_the_current_lines_commit() {
    init();
    let dlg = BlameViewer::new().unwrap();
    let rows: Vec<BlameRow> = [0, 0, 1, 0]
        .into_iter()
        .map(|c| BlameRow {
            commit_index: c,
            ..BlameRow::default()
        })
        .collect();
    dlg.set_rows(ModelRc::new(VecModel::from(rows)));
    // Nothing is highlighted before a line is current.
    assert_eq!(dlg.get_current_commit(), -1);
    dlg.set_current(2);
    assert_eq!(dlg.get_current_commit(), 1);
    dlg.set_current(3);
    assert_eq!(dlg.get_current_commit(), 0);
    // Upstream's defaults for the View menu.
    assert!(dlg.get_show_author() && !dlg.get_show_date() && dlg.get_color_age());
    assert!(dlg.get_detect_0() && !dlg.get_ignore_whitespace() && !dlg.get_first_parent());
}

#[test]
fn left_and_right_scroll_udiff_and_blame_sideways() {
    init();
    let udiff = UDiffViewer::new().unwrap();
    let line = UDiffLine {
        text: "x".repeat(500).into(),
        kind: 0,
    };
    udiff.set_lines(ModelRc::new(VecModel::from(vec![line])));
    udiff.set_max_cols(500);
    sized(udiff.window());
    udiff.show().unwrap();
    let w = udiff.window();
    assert!(udiff.get_max_offset() > 0.0);
    press(w, K::RightArrow);
    press(w, K::RightArrow);
    let two = udiff.get_h_offset();
    assert!(two > 0.0);
    press(w, K::LeftArrow);
    assert!((udiff.get_h_offset() - two / 2.0).abs() < 0.01);
    press(w, K::LeftArrow);
    press(w, K::LeftArrow);
    assert_eq!(udiff.get_h_offset(), 0.0);
    // A shorter longest line clamps the offset.
    udiff.set_h_offset(udiff.get_max_offset());
    udiff.set_max_cols(10);
    assert_eq!(udiff.get_max_offset(), 0.0);
    slint::platform::update_timers_and_animations();
    assert_eq!(udiff.get_h_offset(), 0.0);

    let blame = BlameViewer::new().unwrap();
    blame.set_rows(ModelRc::new(VecModel::from(vec![BlameRow::default()])));
    blame.set_max_cols(500);
    sized(blame.window());
    blame.show().unwrap();
    let w = blame.window();
    press(w, K::RightArrow);
    assert!(blame.get_h_offset() > 0.0);
    press(w, K::LeftArrow);
    assert_eq!(blame.get_h_offset(), 0.0);
    // Up and Down still move the current line.
    press(w, K::DownArrow);
    assert_eq!(blame.get_current(), 0);
}

#[test]
fn viewer_style_takes_the_configured_font() {
    use koopagit_core::settings::Settings;
    init();
    let dlg = UDiffViewer::new().unwrap();
    let mut s = Settings::default();
    viewers::set_style_from(
        &dlg,
        &s,
        "UDiffFontName",
        "UDiffFontSize",
        "Cascadia Code",
        13.0,
    );
    let g = dlg.global::<ViewerStyle>();
    assert_eq!(
        (g.get_mono().as_str(), g.get_font_size()),
        ("Cascadia Code", 13.0)
    );
    s.set("UDiffFontName", "Fira Code");
    s.set("UDiffFontSize", 15);
    viewers::set_style_from(
        &dlg,
        &s,
        "UDiffFontName",
        "UDiffFontSize",
        "Cascadia Code",
        13.0,
    );
    assert_eq!(
        (g.get_mono().as_str(), g.get_font_size()),
        ("Fira Code", 15.0)
    );
    // A garbage or out-of-range size falls back to the default.
    for bad in ["abc", "0"] {
        s.set("UDiffFontSize", bad);
        viewers::set_style_from(
            &dlg,
            &s,
            "UDiffFontName",
            "UDiffFontSize",
            "Cascadia Code",
            13.0,
        );
        assert_eq!(g.get_font_size(), 13.0, "{bad}");
    }
}

fn two_block_diff() -> koopagit_core::diffload::FileDiff {
    use koopagit_core::diffload::{Content, file_diff};
    let old = Content::Text("line a\nline b\nline c\nline d\nline e\nline f\nline g\n".into());
    let new = Content::Text("line a\nline B\nline c\nline d\nline e\nline F\nline g\n".into());
    let d = file_diff(&old, &new, &Default::default());
    assert_eq!(d.blocks.len(), 2);
    d
}

/// KoopaGitMerge opens with the caret on the right side (upstream's
/// LoadViews activates the right view); F7 and friends move it.
#[test]
fn merge_opens_with_the_caret_on_the_right_side() {
    use koopagit_dialogs::diffcaret::Pos;
    use koopagit_dialogs::diffpane::DiffPaneModel;
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    let d = std::sync::Arc::new(two_block_diff());
    let blocks = d.blocks.clone();
    pane.set(d, "left.txt", "right.txt");
    {
        let next = pane.clone();
        dlg.on_next_difference(move || {
            next.key_next_change();
        });
        let previous = pane.clone();
        dlg.on_previous_difference(move || {
            previous.key_previous_change();
        });
    }
    let (closed, on_close) = counter();
    dlg.on_close_viewer(on_close);
    sized(dlg.window());
    dlg.show().unwrap();
    let w = dlg.window();
    let g = dlg.global::<DiffPane>();
    assert_eq!(g.get_focus_side(), 1);
    press(w, K::DownArrow);
    assert_eq!(
        pane.caret(1).pos,
        Pos {
            row: blocks[0] + 1,
            ch: 0
        }
    );
    press(w, K::F7);
    assert_eq!(g.get_current(), blocks[1] as i32);
    assert_eq!(
        pane.caret(1).pos,
        Pos {
            row: blocks[1],
            ch: 0
        }
    );
    alt(w, K::UpArrow);
    assert_eq!(g.get_current(), blocks[0] as i32);
    assert_eq!(
        pane.caret(1).pos,
        Pos {
            row: blocks[0],
            ch: 0
        }
    );
    // The toolbar moves the view only.
    g.invoke_next_change();
    assert_eq!(
        pane.caret(1).pos,
        Pos {
            row: blocks[0],
            ch: 0
        }
    );
    press(w, K::F6);
    assert_eq!(g.get_focus_side(), 0);
    press(w, K::F6);
    assert_eq!(g.get_focus_side(), 1);
    ctrl(w, K::Tab);
    assert_eq!(g.get_focus_side(), 0);
    let current = g.get_current();
    chord(w, [K::Control, K::Shift], K::DownArrow);
    assert_eq!((g.get_current(), g.get_focus_side()), (current, 0));
    press(w, K::Escape);
    assert_eq!(closed.get(), 1);
}

/// Rolling keys in a focused side: End pressed, Down pressed and released,
/// then End released. The side took End, but only remembers Down, so End's
/// release reaches the window; it must not jump the view to the bottom.
#[test]
fn merge_end_released_after_another_key_in_a_side_keeps_the_view() {
    use koopagit_dialogs::diffpane::DiffPaneModel;
    use slint::platform::WindowEvent;
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    let old: String = (0..500).map(|i| format!("line {i}\n")).collect();
    let new = old.replace("line 3\n", "line 3x\n");
    pane.set(
        std::sync::Arc::new(koopagit_core::diffload::file_diff(
            &koopagit_core::diffload::Content::Text(old),
            &koopagit_core::diffload::Content::Text(new),
            &Default::default(),
        )),
        "l",
        "r",
    );
    pane.set_whole_file(true);
    sized(dlg.window());
    dlg.show().unwrap();
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::ZERO);
    let w = dlg.window();
    let g = dlg.global::<DiffPane>();
    assert_eq!(g.get_focus_side(), 1);
    let y = g.get_scroll_y();
    w.dispatch_event(WindowEvent::KeyPressed {
        text: K::End.into(),
    });
    press(w, K::DownArrow);
    w.dispatch_event(WindowEvent::KeyReleased {
        text: K::End.into(),
    });
    assert_eq!(g.get_caret_row(), 4);
    assert_eq!(g.get_scroll_y(), y, "the view stays");
}

/// F7 / Shift+F7 / Alt+Down with a side focused go to the change after or
/// before the caret, not after `current`.
#[test]
fn merge_difference_keys_start_from_the_caret() {
    use koopagit_core::diffload::{Content, file_diff};
    use koopagit_dialogs::diffcaret::Pos;
    use koopagit_dialogs::diffpane::DiffPaneModel;
    init();
    let dlg = DiffViewer::new().unwrap();
    let pane = DiffPaneModel::attach(&dlg);
    let old: String = (0..60).map(|i| format!("line {i}\n")).collect();
    let new: String = (0..60)
        .map(|i| match i {
            10 | 20 | 30 | 40 | 50 => format!("line {i}x\n"),
            _ => format!("line {i}\n"),
        })
        .collect();
    let d = file_diff(
        &Content::Text(old),
        &Content::Text(new),
        &Default::default(),
    );
    assert_eq!(d.blocks, [10, 20, 30, 40, 50]);
    pane.set(std::sync::Arc::new(d), "l", "r");
    pane.set_whole_file(true);
    {
        let next = pane.clone();
        dlg.on_next_difference(move || {
            next.key_next_change();
        });
        let previous = pane.clone();
        dlg.on_previous_difference(move || {
            previous.key_previous_change();
        });
    }
    sized(dlg.window());
    dlg.show().unwrap();
    let w = dlg.window();
    let g = dlg.global::<DiffPane>();
    assert_eq!(g.get_focus_side(), 1);
    let at = |row| Pos { row, ch: 0 };
    assert_eq!((g.get_current(), pane.caret(1).pos), (10, at(10)));
    for _ in 0..15 {
        press(w, K::DownArrow);
    }
    press(w, K::F7);
    assert_eq!((g.get_current(), pane.caret(1).pos), (30, at(30)));
    for _ in 0..15 {
        press(w, K::DownArrow);
    }
    shift(w, K::F7);
    assert_eq!((g.get_current(), pane.caret(1).pos), (40, at(40)));
    for _ in 0..12 {
        press(w, K::UpArrow);
    }
    alt(w, K::DownArrow);
    assert_eq!((g.get_current(), pane.caret(1).pos), (30, at(30)));
}
