//! F1 and the Help button: every dialog opens its TortoiseGit manual page
//! (docs/superpowers/specs/2026-12-09-help-a-help-button-and-f1-in-every-dialo-design.md).

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::*;
use i_slint_backend_testing::ElementHandle;
use koopagit_dialogs::*;
use slint::ComponentHandle;
use slint::platform::Key;

/// Every topic `HelpBridge.open` received, in order.
type Opened = Rc<RefCell<Vec<String>>>;

fn capture<C>(c: &C) -> Opened
where
    C: ComponentHandle,
    for<'a> HelpBridge<'a>: slint::Global<'a, C>,
{
    let opened: Opened = Rc::default();
    let sink = opened.clone();
    c.global::<HelpBridge>()
        .on_open(move |topic| sink.borrow_mut().push(topic.to_string()));
    opened
}

fn help_buttons<C: ComponentHandle + 'static>(c: &C) -> Vec<ElementHandle> {
    ElementHandle::find_by_accessible_label(c, "Help").collect()
}

#[test]
fn f1_in_reset_opens_its_page() {
    init();
    let dlg = ResetDialog::new().unwrap();
    let opened = capture(&dlg);
    dlg.show().unwrap();
    press(dlg.window(), K::F1);
    assert_eq!(*opened.borrow(), ["HIDD_RESET"]);
    assert_eq!(help::page("HIDD_RESET"), "tgit-dug-reset.html");
}

#[test]
fn f1_with_a_modifier_does_nothing() {
    init();
    let dlg = ResetDialog::new().unwrap();
    let opened = capture(&dlg);
    dlg.show().unwrap();
    shift(dlg.window(), K::F1);
    ctrl(dlg.window(), K::F1);
    alt(dlg.window(), K::F1);
    chord(dlg.window(), [Key::Meta], K::F1);
    assert!(opened.borrow().is_empty(), "got {:?}", opened.borrow());
}

#[test]
fn f1_in_a_message_box_does_nothing() {
    init();
    let dlg = MessageBox::new().unwrap();
    let opened = capture(&dlg);
    dlg.show().unwrap();
    press(dlg.window(), K::F1);
    assert!(opened.borrow().is_empty(), "got {:?}", opened.borrow());
    assert!(help_buttons(&dlg).is_empty());
}

#[test]
fn reset_help_button_opens_the_same_page() {
    init();
    let dlg = ResetDialog::new().unwrap();
    let opened = capture(&dlg);
    dlg.show().unwrap();
    let buttons = help_buttons(&dlg);
    assert_eq!(buttons.len(), 1, "one Help button");
    buttons[0].invoke_accessible_default_action();
    assert_eq!(*opened.borrow(), ["HIDD_RESET"]);
}

#[test]
fn f1_works_while_a_text_box_has_focus() {
    init();
    let dlg = ResetDialog::new().unwrap();
    let opened = capture(&dlg);
    dlg.show().unwrap();
    // Alt+C focuses the commit box of ChooseVersion.
    enable_access_keys!(dlg);
    alt(dlg.window(), "c");
    press(dlg.window(), K::F1);
    assert_eq!(*opened.borrow(), ["HIDD_RESET"]);
}

/// Shows `dlg`, presses F1 and clicks its Help buttons; returns what went wrong.
fn check_window<C>(name: &str, dlg: &C, topic: &str, page: &str, button: bool) -> Vec<String>
where
    C: ComponentHandle + 'static,
    for<'a> HelpBridge<'a>: slint::Global<'a, C>,
{
    let mut failures = Vec::new();
    let opened = capture(dlg);
    dlg.show().unwrap();
    press(dlg.window(), K::F1);
    let sent = opened.borrow_mut().drain(..).collect::<Vec<_>>();
    if sent != [topic] {
        failures.push(format!("{name}: F1 sent {sent:?}, expected [{topic:?}]"));
    }
    if help::page(topic) != page {
        failures.push(format!(
            "{name}: {topic} resolves to {:?}, expected {page:?}",
            help::page(topic)
        ));
    }
    let buttons = help_buttons(dlg);
    match (button, buttons.len()) {
        (true, 1) => {
            buttons[0].invoke_accessible_default_action();
            let sent = opened.borrow_mut().drain(..).collect::<Vec<_>>();
            if sent != [topic] {
                failures.push(format!("{name}: Help sent {sent:?}, expected [{topic:?}]"));
            }
        }
        (true, n) => failures.push(format!("{name}: {n} Help buttons, expected 1")),
        (false, 0) => {}
        (false, n) => failures.push(format!("{name}: {n} Help buttons, expected none")),
    }
    dlg.hide().unwrap();
    failures
}

/// One row of the help table: the window, the topic F1 must send, the page it
/// resolves to, whether it has a Help button, and the inputs Rust sets.
macro_rules! row {
    ($failures:ident, $covered:ident, $ty:ident, $topic:literal, $page:literal, $button:expr) => {
        row!(
            $failures,
            $covered,
            $ty,
            $topic,
            $page,
            $button,
            |_: &$ty| {}
        )
    };
    ($failures:ident, $covered:ident, $ty:ident, $topic:literal, $page:literal, $button:expr, $setup:expr) => {{
        let dlg = $ty::new().unwrap();
        ($setup)(&dlg);
        $failures.extend(check_window(
            concat!(stringify!($ty), " (", $topic, ")"),
            &dlg,
            $topic,
            $page,
            $button,
        ));
        $covered.push(stringify!($ty));
    }};
}

const BUTTON: bool = true;

/// "Dialogs with a Help button and F1" in the spec.
fn button_rows(failures: &mut Vec<String>, covered: &mut Vec<&'static str>) {
    row!(
        failures,
        covered,
        CommitDialog,
        "HIDD_COMMITDLG",
        "tgit-dug-commit.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        LogDialog,
        "HIDD_LOGMESSAGE",
        "tgit-dug-showlog.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        FileListDialog,
        "HIDD_ADD",
        "tgit-dug-add.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        RepoBrowserDialog,
        "HIDD_REPOSITORY_BROWSER",
        "tgit-dug-repobrowser.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        ExportDialog,
        "HIDD_EXPORT",
        "tgit-dug-export.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        CloneDialog,
        "HIDD_CLONE",
        "tgit-dug-clone.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        PullFetchDialog,
        "HIDD_PULLFETCH",
        "tgit-dug-pull.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        PushDialog,
        "HIDD_PUSH",
        "tgit-dug-push.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        SvnDcommitDialog,
        "HIDD_SVNDCOMMITTYPE",
        "tgit-dug-svn-dcommit.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        RequestPullDialog,
        "HIDD_REQUESTPULL",
        "tgit-dug-patch.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        SwitchDialog,
        "HIDD_GITSWITCH",
        "tgit-dug-checkout.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        BranchTagDialog,
        "HIDD_NEW_BRANCH_TAG",
        "tgit-dug-branchtag.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        ApplyPatchDialog,
        "HIDD_APPLY_PATCH_LIST",
        "tgit-dug-patch.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        FormatPatchDialog,
        "HIDD_FORMAT_PATCH",
        "tgit-dug-patch.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        MergeDialog,
        "HIDD_MERGE",
        "tgit-dug-merge.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        AbortMergeDialog,
        "HIDD_MERGEABORT",
        "tgit-dug-reset.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        ResetDialog,
        "HIDD_RESET",
        "tgit-dug-reset.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        RebaseDialog,
        "HIDD_REBASE",
        "tgit-dug-rebase.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        RefLogDialog,
        "HIDD_REFLOG",
        "tgit-dug-reflog.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        SubmoduleAddDialog,
        "HIDD_SUBMODULE_ADD",
        "tgit-dug-submodules.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        SendMailDialog,
        "HIDD_SENDMAIL",
        "tgit-dug-patch.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        SyncDialog,
        "HIDD_SYNC",
        "tgit-dug-sync.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        CleanDialog,
        "HIDD_CLEAN",
        "tgit-dug-cleanup.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        CreateRepoDialog,
        "HIDD_CREATEREPO",
        "tgit-dug-create.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        StashDialog,
        "HIDD_STASH",
        "tgit-dug-stash.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        IgnoreDialog,
        "HIDD_IGNORE",
        "tgit-dug-ignore.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        BrowseRefsDialog,
        "HIDD_BROWSE_REFS",
        "tgit-dug-browse-ref.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        NewWorktreeDialog,
        "HIDD_WORKTREE_CREATE",
        "tgit-dug-worktrees.html#tgit-dug-worktree-create",
        BUTTON
    );
    row!(
        failures,
        covered,
        WorktreeListDialog,
        "HIDD_WORKTREE_LIST",
        "tgit-dug-worktrees.html",
        BUTTON
    );
    row!(
        failures,
        covered,
        SettingsDialog,
        "HIDD_SETTINGSMAIN",
        "tgit-dug-settings.html#tgit-dug-settings-main",
        BUTTON
    );
}

#[test]
fn every_dialog_with_a_help_button_opens_its_page() {
    init();
    let mut failures = Vec::new();
    let mut covered = Vec::new();
    button_rows(&mut failures, &mut covered);
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
