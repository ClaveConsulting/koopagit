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
