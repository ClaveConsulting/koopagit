//! No dialog has a Help button, and F1 does nothing
//! (docs/superpowers/specs/2026-12-11-remove-the-help-button-that-opens-the-to-design.md).

mod common;

use common::*;
use i_slint_backend_testing::ElementHandle;
use koopagit_dialogs::*;
use slint::ComponentHandle;

/// Shows `dlg` and returns what is wrong: an element labelled `Help`.
fn check_window<C: ComponentHandle + 'static>(name: &str, dlg: &C) -> Vec<String> {
    dlg.show().unwrap();
    let found = ElementHandle::find_by_accessible_label(dlg, "Help").count();
    // F1 must be harmless wherever the focus is.
    press(dlg.window(), K::F1);
    dlg.hide().unwrap();
    if found == 0 {
        Vec::new()
    } else {
        vec![format!("{name}: {found} element(s) labelled Help")]
    }
}

macro_rules! check {
    ($failures:ident, $ty:ident) => {
        check!($failures, $ty, |_: &$ty| {})
    };
    ($failures:ident, $ty:ident, $setup:expr) => {{
        let dlg = $ty::new().unwrap();
        ($setup)(&dlg);
        $failures.extend(check_window(stringify!($ty), &dlg));
    }};
}

/// The windows of the #77 spec's table "Dialogs with a Help button and F1", with the
/// inputs Rust sets, and the First Start wizard on each of its pages.
fn windows(failures: &mut Vec<String>) {
    check!(failures, CommitDialog);
    check!(failures, LogDialog);
    check!(failures, FileListDialog);
    check!(failures, RepoBrowserDialog);
    check!(failures, ExportDialog);
    check!(failures, CloneDialog);
    check!(failures, PullFetchDialog);
    check!(failures, PushDialog);
    check!(failures, SvnDcommitDialog);
    check!(failures, RequestPullDialog);
    check!(failures, SwitchDialog);
    check!(failures, BranchTagDialog);
    check!(failures, ApplyPatchDialog);
    check!(failures, FormatPatchDialog);
    check!(failures, MergeDialog);
    check!(failures, AbortMergeDialog);
    check!(failures, ResetDialog);
    check!(failures, RebaseDialog);
    check!(failures, RefLogDialog);
    check!(failures, SubmoduleAddDialog);
    check!(failures, SubmoduleUpdateDialog);
    check!(failures, SendMailDialog);
    check!(failures, SyncDialog);
    check!(failures, CleanDialog);
    check!(failures, CreateRepoDialog);
    check!(failures, StashDialog);
    check!(failures, IgnoreDialog);
    check!(failures, BrowseRefsDialog);
    check!(failures, NewWorktreeDialog);
    check!(failures, WorktreeListDialog);
    check!(failures, SettingsDialog);
    check!(failures, BugtraqRegexTester);
    check!(failures, AboutDialog);
    check!(failures, FileDiffDialog);
    check!(failures, SubmoduleDiffDialog);
    check!(failures, WorkingTreeDialog);
    check!(failures, StatisticsDialog);
    check!(failures, NotesDialog);
    check!(failures, InputDialog);
    check!(failures, ProgressDialog);
    check!(failures, ListProgressDialog);
    check!(failures, RevisionGraphDialog);
    check!(failures, DeleteRemoteTagDialog);
    check!(failures, CommitIsOnRefsDialog);
    check!(failures, SvnIgnoreDialog);
    for page in 0..=4 {
        check!(failures, FirstStartDialog, |d: &FirstStartDialog| d
            .set_page(page));
    }
}

#[test]
fn no_dialog_has_a_help_button() {
    init();
    let mut failures = Vec::new();
    windows(&mut failures);
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
