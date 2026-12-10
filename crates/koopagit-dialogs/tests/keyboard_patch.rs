//! The patch pane's find bar keys (docs/spec/spec-keyboard.md §3.11) in the
//! Changed Files dialog, which shares the pane with the Commit dialog.

mod common;

use std::cell::Cell;
use std::rc::Rc;

use common::*;
use koopagit_dialogs::*;
use slint::{ComponentHandle, ModelRc, VecModel};

/// Counts of the pane's `find(true)`, `find(false)` and `close()` calls.
struct Calls {
    next: Rc<Cell<u32>>,
    prev: Rc<Cell<u32>>,
    close: Rc<Cell<u32>>,
}

fn watch<C: ComponentHandle>(dlg: &C) -> Calls
where
    for<'a> PatchPane<'a>: slint::Global<'a, C>,
{
    let calls = Calls {
        next: Rc::new(Cell::new(0)),
        prev: Rc::new(Cell::new(0)),
        close: Rc::new(Cell::new(0)),
    };
    let g = dlg.global::<PatchPane>();
    let (next, prev) = (calls.next.clone(), calls.prev.clone());
    g.on_find(move |forward| {
        let c = if forward { &next } else { &prev };
        c.set(c.get() + 1);
    });
    let close = calls.close.clone();
    g.on_close(move || close.set(close.get() + 1));
    g.set_lines(ModelRc::new(VecModel::from(
        (0..20)
            .map(|i| UDiffLine {
                text: format!("line {i}").into(),
                kind: 0,
            })
            .collect::<Vec<_>>(),
    )));
    calls
}

fn find_bar_keys<C: ComponentHandle>(dlg: &C)
where
    for<'a> PatchPane<'a>: slint::Global<'a, C>,
{
    let calls = watch(dlg);
    let g = dlg.global::<PatchPane>();
    let w = dlg.window();

    // With no find text, F3 / Shift+F3 / Alt+N / Alt+P show the find bar.
    assert!(!g.get_find_visible());
    press(w, K::F3);
    assert!(g.get_find_visible());
    assert_eq!((calls.next.get(), calls.prev.get()), (0, 0));
    // Esc hides the bar, a second Esc closes the pane.
    press(w, K::Escape);
    assert!(!g.get_find_visible());
    assert_eq!(calls.close.get(), 0);
    press(w, K::Escape);
    assert_eq!(calls.close.get(), 1);
    shift(w, K::F3);
    assert!(g.get_find_visible());
    press(w, K::Escape);
    alt(w, "n");
    assert!(g.get_find_visible());
    press(w, K::Escape);
    alt(w, "p");
    assert!(g.get_find_visible());
    press(w, K::Escape);
    assert_eq!((calls.next.get(), calls.prev.get()), (0, 0));

    // Ctrl+F shows the bar from the list.
    ctrl(w, "f");
    assert!(g.get_find_visible());
    press(w, K::Escape);
    assert!(!g.get_find_visible());

    // With a find text the keys search.
    g.set_find_text("line".into());
    press(w, K::F3);
    alt(w, "n");
    assert_eq!((calls.next.get(), calls.prev.get()), (2, 0));
    shift(w, K::F3);
    alt(w, "p");
    assert_eq!((calls.next.get(), calls.prev.get()), (2, 2));
    assert!(!g.get_find_visible());

    // Alt+C toggles Match case.
    assert!(!g.get_match_case());
    alt(w, "c");
    assert!(g.get_match_case());
    alt(w, "c");
    assert!(!g.get_match_case());

    // The keys work while the find edit has the focus.
    ctrl(w, "f");
    assert!(g.get_find_visible());
    press(w, K::F3);
    assert_eq!(calls.next.get(), 3);
    press(w, K::Escape);
    assert!(!g.get_find_visible());
    assert_eq!(calls.close.get(), 1);
}

#[test]
fn commit_patch_find_keys_beat_the_dialogs_keys() {
    init();
    let dlg = CommitDialog::new().unwrap();
    enable_access_keys!(dlg);
    let links = Rc::new(Cell::new(0u32));
    {
        let links = links.clone();
        dlg.on_check_links(move |_, _| links.set(links.get() + 1));
    }
    let (committed, on_commit) = counter();
    let (cancelled, on_cancel) = counter();
    dlg.on_commit(on_commit);
    dlg.on_cancel(on_cancel);
    dlg.set_ok_enabled(true);
    dlg.set_patch_visible(true);
    dlg.show().unwrap();
    dlg.invoke_focus_patch();
    find_bar_keys(&dlg);
    // Alt+N, Alt+P and Esc in the pane were the pane's.
    assert_eq!((links.get(), committed.get(), cancelled.get()), (0, 0, 0));
    // Outside the pane they are the dialog's again.
    dlg.invoke_focus_list();
    let w = dlg.window();
    alt(w, "n");
    assert_eq!(links.get(), 1);
    alt(w, "p");
    assert_eq!(committed.get(), 1);
    press(w, K::Escape);
    assert_eq!(cancelled.get(), 1);
}

#[test]
fn changed_files_patch_find_keys() {
    init();
    let dlg = FileDiffDialog::new().unwrap();
    enable_access_keys!(dlg);
    dlg.set_patch_visible(true);
    dlg.show().unwrap();
    dlg.invoke_focus_patch();
    find_bar_keys(&dlg);
}

/// The find bar's search moves the match and scrolls it into view.
#[test]
fn find_selects_the_match_and_scrolls_to_it() {
    init();
    let dlg = FileDiffDialog::new().unwrap();
    dlg.set_patch_visible(true);
    dlg.window()
        .set_size(slint::LogicalSize::new(1100.0, 700.0));
    dlg.show().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let ctl = koopagit_dialogs::patchpane::PatchPaneCtl::new(
        &dlg,
        &koopagit_core::settings::Settings::default(),
        koopagit_core::git_cli::Git::new(dir.path()),
        || {},
    );
    let text: String = (0..300).map(|i| format!("+line {i}\n")).collect();
    ctl.show_text(&text);
    assert_eq!(ctl.line_count(), 300);
    let g = dlg.global::<PatchPane>();
    g.set_find_text("line 250".into());
    g.invoke_find_edited();
    assert_eq!(
        (g.get_match_line(), g.get_match_col(), g.get_match_len()),
        (250, 1, 8)
    );
    assert!(!g.get_not_found());
    assert!(g.get_scroll_y() < 0.0, "the match is scrolled into view");
    // "line 2" next: the first one after the current match.
    g.set_find_text("line 29".into());
    g.invoke_find_edited();
    assert_eq!(g.get_match_line(), 290);
    g.invoke_find(false);
    assert_eq!(g.get_match_line(), 29);
    g.invoke_find(true);
    assert_eq!(g.get_match_line(), 290);
    // No further match: the current one stays and the edit turns red.
    g.invoke_find(true);
    assert_eq!(g.get_match_line(), 291);
    g.set_find_text("line 29x".into());
    g.invoke_find_edited();
    assert!(g.get_not_found());
    assert_eq!(g.get_match_line(), 291);
    // New text resets the match.
    ctl.show_text("+other\n");
    assert_eq!(g.get_match_line(), -1);
    assert!(!g.get_not_found());
}

/// How many elements of `dlg` carry the accessible label `label`.
fn labelled<C: ComponentHandle>(dlg: &C, label: &str) -> usize {
    use i_slint_backend_testing::ElementRoot;
    let label = label.to_owned();
    dlg.root_element()
        .query_descendants()
        .match_predicate(move |e| e.accessible_label().as_deref() == Some(label.as_str()))
        .find_all()
        .len()
}

#[test]
fn show_diff_to_last_commit_exists_only_while_amending() {
    init();
    let dlg = CommitDialog::new().unwrap();
    dlg.show().unwrap();
    let label = "Show diff to last commit";
    assert_eq!(labelled(&dlg, label), 0);
    dlg.set_amend(true);
    assert_eq!(labelled(&dlg, label), 1);
    dlg.set_amend(false);
    assert_eq!(labelled(&dlg, label), 0);
}
