//! The Commit dialog's message editor must fill its group box. A
//! `ContextMenuArea` is not a layout, so an editor without its own size
//! collapses to nothing and is not drawn.

mod common;

use common::*;
use i_slint_backend_testing::{AccessibleRole, ElementRoot};
use koopagit_dialogs::CommitDialog;
use slint::ComponentHandle;

#[test]
fn commit_message_editor_fills_the_message_group() {
    init();
    let dlg = CommitDialog::new().unwrap();
    let probe = "layout probe";
    dlg.set_message(probe.into());
    dlg.show().unwrap();

    let editor = dlg
        .root_element()
        .query_descendants()
        .match_predicate(|e| {
            e.accessible_role() == Some(AccessibleRole::TextInput)
                && e.accessible_value().as_deref() == Some(probe)
        })
        .find_first()
        .expect("the message editor is in the dialog");
    let size = editor.size();
    assert!(
        size.width >= 200.0 && size.height >= 60.0,
        "the message editor collapsed to {}x{}",
        size.width,
        size.height
    );
}

/// The width marker sits at N characters of the editor's font: more
/// characters put it further right, and none leaves it unmeasured.
#[test]
fn commit_width_marker_follows_its_character_count() {
    init();
    let dlg = CommitDialog::new().unwrap();
    dlg.show().unwrap();
    let x_for = |n: usize| {
        dlg.set_width_marker_text("0".repeat(n).into());
        dlg.get_width_marker_x()
    };
    let (none, short, long) = (x_for(0), x_for(10), x_for(40));
    assert!(short > none, "{short} vs {none}");
    assert!(long > short, "{long} vs {short}");
}

/// Before the first list load the dialog counts as having no parent, so
/// "Show diff to last commit" starts checked: a root commit never gets a
/// `HEAD~1` base.
#[test]
fn show_diff_to_last_commit_starts_checked() {
    init();
    let dlg = CommitDialog::new().unwrap();
    assert!(dlg.get_amend_diff_last());
    assert!(!dlg.get_amend_diff_last_enabled());
}

/// How many elements of `dlg` carry the accessible label `label`.
fn labelled(dlg: &CommitDialog, label: &str) -> usize {
    let label = label.to_owned();
    dlg.root_element()
        .query_descendants()
        .match_predicate(move |e| e.accessible_label().as_deref() == Some(label.as_str()))
        .find_all()
        .len()
}

/// With staging support, "View Patch>>" gives way to the two partial links,
/// and the open mode's link reads "Hide ...<<".
#[test]
fn staging_support_swaps_the_patch_links() {
    init();
    let dlg = CommitDialog::new().unwrap();
    dlg.show().unwrap();
    assert_eq!(labelled(&dlg, "Staging support (EXPERIMENTAL)"), 1);
    assert_eq!(labelled(&dlg, "View Patch>>"), 1);
    assert_eq!(labelled(&dlg, "Partial Staging>>"), 0);
    dlg.set_staging_support(true);
    assert_eq!(labelled(&dlg, "View Patch>>"), 0);
    assert_eq!(labelled(&dlg, "Partial Staging>>"), 1);
    assert_eq!(labelled(&dlg, "Partial Unstaging>>"), 1);
    dlg.set_patch_mode(1);
    dlg.set_patch_visible(true);
    assert_eq!(labelled(&dlg, "Hide Staging<<"), 1);
    assert_eq!(labelled(&dlg, "Partial Unstaging>>"), 1);
    dlg.set_patch_mode(2);
    assert_eq!(labelled(&dlg, "Partial Staging>>"), 1);
    assert_eq!(labelled(&dlg, "Hide Unstaging<<"), 1);
}

/// A click on a partially staged row's square unchecks it.
#[test]
fn clicking_a_partial_row_unchecks_it() {
    init();
    let dlg = CommitDialog::new().unwrap();
    dlg.window()
        .set_size(slint::LogicalSize::new(1000.0, 800.0));
    let rows = vec![koopagit_dialogs::FileRow {
        checked: true,
        partial: true,
        path: "a.txt".into(),
        ..Default::default()
    }];
    dlg.set_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
    let toggled = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    {
        let toggled = toggled.clone();
        dlg.on_row_toggled(move |i, c| toggled.borrow_mut().push((i, c)));
    }
    dlg.show().unwrap();
    let square = dlg
        .root_element()
        .query_descendants()
        .match_predicate(|e| {
            e.accessible_role() == Some(AccessibleRole::Checkbox)
                && e.accessible_label().unwrap_or_default().is_empty()
                && e.accessible_checked() == Some(true)
        })
        .find_first()
        .expect("the partial row's check box");
    let (pos, size) = (square.absolute_position(), square.size());
    click(
        dlg.window(),
        pos.x + size.width / 2.0,
        pos.y + size.height / 2.0,
        slint::platform::PointerEventButton::Left,
    );
    assert_eq!(*toggled.borrow(), [(0, false)]);
}
