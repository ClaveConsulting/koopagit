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
