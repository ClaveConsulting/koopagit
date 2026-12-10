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
        SubmoduleUpdateDialog,
        "HIDD_SUBMODULE_UPDATE",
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
        BUTTON,
        |d: &SettingsDialog| d.set_page_help_topics(settings_topics(true))
    );
    row!(
        failures,
        covered,
        FileListDialog,
        "HIDD_REVERT",
        "tgit-dug-revert.html",
        BUTTON,
        |d: &FileListDialog| d.set_help_topic("HIDD_REVERT".into())
    );
    row!(
        failures,
        covered,
        FileListDialog,
        "HIDD_RESOLVE",
        "tgit-dug-conflicts.html",
        BUTTON,
        |d: &FileListDialog| d.set_help_topic("HIDD_RESOLVE".into())
    );
}

const NO_BUTTON: bool = false;

/// "Dialogs with F1 only" in the spec.
fn f1_rows(failures: &mut Vec<String>, covered: &mut Vec<&'static str>) {
    row!(
        failures,
        covered,
        BugtraqRegexTester,
        "HIDD_BUGTRAQREGEXTESTER",
        "tgit-dug-bugtracker.html#tgit-dug-bugtracker-link-regex",
        NO_BUTTON
    );
    row!(
        failures,
        covered,
        AboutDialog,
        "HIDD_ABOUT",
        "tgit-introduction.html",
        NO_BUTTON
    );
    row!(
        failures,
        covered,
        FileDiffDialog,
        "HIDD_DIFFFILES",
        "tgit-dug-diff.html#tgit-dug-compare-revs",
        NO_BUTTON
    );
    row!(
        failures,
        covered,
        SubmoduleDiffDialog,
        "HIDD_DIFFSUBMODULE",
        "tgit-dug-diff.html#tgit-dug-submodulediff",
        NO_BUTTON
    );
    row!(
        failures,
        covered,
        WorkingTreeDialog,
        "HIDD_CHANGEDFILES",
        "tgit-dug-wcstatus.html#tgit-dug-wcstatus-2",
        NO_BUTTON
    );
    row!(
        failures,
        covered,
        StatisticsDialog,
        "HIDD_STATGRAPH",
        "tgit-dug-showlog.html#tgit-dug-showlog-5",
        NO_BUTTON
    );
    row!(
        failures,
        covered,
        NotesDialog,
        "HIDD_INPUTDLG",
        "tgit-dug-ignore.html",
        NO_BUTTON
    );
    row!(
        failures,
        covered,
        InputDialog,
        "HIDD_INPUTDLG",
        "tgit-dug-ignore.html",
        NO_BUTTON
    );
    row!(
        failures,
        covered,
        InputDialog,
        "HIDD_RENAME",
        "tgit-dug-delete-copy-move.html#tgit-dug-delete-copy-move-move",
        NO_BUTTON,
        |d: &InputDialog| d.set_help_topic(fileops::RENAME_HELP.into())
    );
    row!(
        failures,
        covered,
        InputDialog,
        "HIDD_BISECTSTART",
        "tgit-dug-bisect.html",
        NO_BUTTON,
        |d: &InputDialog| d.set_help_topic(misc::BISECT_START_HELP.into())
    );
    row!(
        failures,
        covered,
        ProgressDialog,
        "HIDD_GITPROGRESS",
        "tgit-dug.html",
        NO_BUTTON
    );
    // `CGitProgressDlg` (`IDD_SVNPROGRESS`): Add, Revert and Resolve.
    row!(
        failures,
        covered,
        ListProgressDialog,
        "HIDD_SVNPROGRESS",
        "tgit-dug.html",
        NO_BUTTON
    );
    row!(
        failures,
        covered,
        RevisionGraphDialog,
        "HIDD_REVISIONGRAPH",
        "tgit-dug-revgraph.html",
        NO_BUTTON
    );
    row!(
        failures,
        covered,
        DeleteRemoteTagDialog,
        "HIDD_DELETEREMOTETAG",
        "tgit-dug-browse-ref.html",
        NO_BUTTON
    );
    row!(
        failures,
        covered,
        CommitIsOnRefsDialog,
        "HIDD_COMMITISONREFS",
        "index.html",
        NO_BUTTON
    );
    row!(
        failures,
        covered,
        SvnIgnoreDialog,
        "HIDD_SVNIGNORE",
        "index.html",
        NO_BUTTON
    );
    row!(
        failures,
        covered,
        FirstStartDialog,
        "HIDD_FIRSTSTARTWIZARD_START",
        "index.html",
        NO_BUTTON,
        |d: &FirstStartDialog| d.set_page(0)
    );
    row!(
        failures,
        covered,
        FirstStartDialog,
        "HIDD_FIRSTSTARTWIZARD_LANGUAGE",
        "tgit-intro-install.html#tgit-intro-install-lang",
        NO_BUTTON,
        |d: &FirstStartDialog| d.set_page(1)
    );
    row!(
        failures,
        covered,
        FirstStartDialog,
        "HIDD_FIRSTSTARTWIZARD_GIT",
        "tgit-dug-settings.html#tgit-dug-settings-main",
        NO_BUTTON,
        |d: &FirstStartDialog| d.set_page(2)
    );
    row!(
        failures,
        covered,
        FirstStartDialog,
        "HIDD_FIRSTSTARTWIZARD_USER",
        "tgit-dug-settings.html#tgit-dug-settings-config",
        NO_BUTTON,
        |d: &FirstStartDialog| d.set_page(3)
    );
    row!(
        failures,
        covered,
        FirstStartDialog,
        "HIDD_FIRSTSTARTWIZARD_AUTHENTICATION",
        "tgit-dug-general.html#tgit-dug-general-auth",
        NO_BUTTON,
        |d: &FirstStartDialog| d.set_page(4)
    );
}

/// "Windows that get neither" in the spec.
const NO_HELP: &[&str] = &[
    "MessageBox",
    "AskPassDialog",
    "DiffViewer",
    "ConflictViewer",
    "UDiffViewer",
    "BlameViewer",
    // Upstream's LFS Locks dialog has no Help button (docs/divergences.md).
    "LfsLocksDialog",
];

/// The Settings pages' topics in page order, as `settings::run` fills them.
fn settings_topics(in_repo: bool) -> slint::ModelRc<slint::SharedString> {
    let env = settings::pages::Env {
        in_repo,
        ..Default::default()
    };
    let topics: Vec<slint::SharedString> = settings::pages::pages(&env)
        .iter()
        .map(|p| p.help.into())
        .collect();
    slint::ModelRc::new(slint::VecModel::from(topics))
}

/// Every `export component <Name> inherits KoopaWindow` in `koopagit-ui/ui`.
fn windows_in_ui() -> Vec<String> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../koopagit-ui/ui");
    let mut names = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "slint") {
            continue;
        }
        for line in std::fs::read_to_string(&path).unwrap().lines() {
            if let Some(rest) = line.trim().strip_prefix("export component ")
                && let Some((name, base)) = rest.split_once(" inherits ")
                && base.trim_start().starts_with("KoopaWindow")
            {
                names.push(name.trim().to_owned());
            }
        }
    }
    names.sort();
    names
}

#[test]
fn every_dialog_opens_its_page() {
    init();
    let mut failures = Vec::new();
    let mut covered = Vec::new();
    button_rows(&mut failures, &mut covered);
    f1_rows(&mut failures, &mut covered);
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));

    let windows = windows_in_ui();
    assert!(windows.len() > 40, "found only {windows:?}");
    let missing: Vec<&String> = windows
        .iter()
        .filter(|w| !covered.contains(&w.as_str()) && !NO_HELP.contains(&w.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "windows without a help row: {missing:?}"
    );
    let stale: Vec<&&str> = NO_HELP
        .iter()
        .filter(|w| !windows.contains(&w.to_string()))
        .collect();
    assert!(
        stale.is_empty(),
        "excluded windows that no longer exist: {stale:?}"
    );
}

#[test]
fn settings_help_follows_the_page() {
    init();
    for in_repo in [false, true] {
        let env = settings::pages::Env {
            in_repo,
            ..Default::default()
        };
        let pages = settings::pages::pages(&env);
        let dlg = SettingsDialog::new().unwrap();
        dlg.set_page_help_topics(settings_topics(in_repo));
        let opened = capture(&dlg);
        dlg.show().unwrap();
        for (i, page) in pages.iter().enumerate() {
            dlg.set_page(i as i32);
            press(dlg.window(), K::F1);
            help_buttons(&dlg)[0].invoke_accessible_default_action();
            let sent = opened.borrow_mut().drain(..).collect::<Vec<_>>();
            assert_eq!(sent, [page.help, page.help], "page {}", page.id);
        }
        dlg.hide().unwrap();
    }
}

#[test]
fn settings_page_topics_match_the_spec() {
    let env = settings::pages::Env {
        in_repo: true,
        ..Default::default()
    };
    let got: Vec<(&str, &str)> = settings::pages::pages(&env)
        .iter()
        .map(|p| (p.id, p.help))
        .collect();
    assert_eq!(
        got,
        [
            ("main", "HIDD_SETTINGSMAIN"),
            ("look", "HIDD_SETTINGSLOOKANDFEEL"),
            ("extmenu", "HIDD_SETTINGSEXTMENU"),
            ("dialog", "HIDD_SETTINGSDIALOGS"),
            ("dialog2", "HIDD_SETTINGSDIALOGS2"),
            ("dialog3", "HIDD_SETTINGSDIALOGS3"),
            ("color1", "HIDD_SETTINGSCOLORS_1"),
            ("color2", "HIDD_SETTINGSCOLORS_2"),
            ("color3", "HIDD_SETTINGSCOLORS_3"),
            ("alternativeeditor", "HIDD_SETTINGSPROGSALTERNATIVEEDITOR"),
            ("gitconfig", "HIDD_SETTINGIT_CONFIG"),
            ("gitremote", "HIDD_SETTINREMOTE"),
            ("gitcredential", "HIDD_SETTINGSCREDENTIAL"),
            ("hooks", "HIDD_SETTINGSHOOKS"),
            ("bugtraq", "HIDD_SETTINGSBUGTRAQ"),
            ("bugtraqconfig", "HIDD_SETTINGSBUGTRAQ_CONFIG"),
            ("overlay", "HIDD_SETTINGSOVERLAY"),
            ("overlays", "HIDD_SETOVERLAYICONS"),
            ("proxy", "HIDD_SETTINGSPROXY"),
            ("smtp", "HIDD_SETTINGSMTP"),
            ("diff", "HIDD_SETTINGSPROGSDIFF"),
            ("merge", "HIDD_SETTINGSPROGSMERGE"),
            ("save", "HIDD_SETTINGSSAVEDDATA"),
            ("blame", "HIDD_SETTINGSTBLAME"),
            ("udiff", "HIDD_SETTINGSUDIFF"),
            ("advanced", "HIDD_SETTINGS_CONFIG"),
        ]
    );
}

/// The left edge of the only element labelled `label`.
fn x_of<C: ComponentHandle + 'static>(c: &C, label: &str) -> f32 {
    let found: Vec<ElementHandle> = ElementHandle::find_by_accessible_label(c, label).collect();
    assert_eq!(found.len(), 1, "one {label:?}");
    found[0].absolute_position().x
}

#[test]
fn help_is_the_last_button_of_its_row() {
    init();
    let dlg = RebaseDialog::new().unwrap();
    dlg.show().unwrap();
    let help = x_of(&dlg, "Help");
    for other in ["Start Rebase", "Abort"] {
        assert!(x_of(&dlg, other) < help, "{other} is right of Help");
    }
    dlg.hide().unwrap();
    let dlg = ResetDialog::new().unwrap();
    dlg.show().unwrap();
    let help = x_of(&dlg, "Help");
    for other in ["OK", "Cancel"] {
        assert!(x_of(&dlg, other) < help, "{other} is right of Help");
    }
}
