//! The Log's Dialogs 1 display settings: the log font in the message pane and,
//! when asked for, in the lists; the full message, labels on the right and
//! symbolized upstream labels in the Message column (one test per binary: the testing backend's
//! event loop can be set up once per process).

mod common;

use common::*;
use koopagit_core::git_cli::Git;
use koopagit_core::launcher::Invocation;
use koopagit_core::settings::Settings;
use koopagit_dialogs::log;
use slint::{ComponentHandle, Model};

#[test]
fn log_font() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let dir = tempfile::tempdir().unwrap();
    let wd = dir.path().to_owned();
    let git = Git::new(&wd);
    git.run(["init", "-q", "-b", "main"]).unwrap();
    git.run(["config", "user.name", "T"]).unwrap();
    git.run(["config", "user.email", "t@example.com"]).unwrap();
    std::fs::write(wd.join("a.txt"), "one\n").unwrap();
    git.run(["add", "-A"]).unwrap();
    git.run(["commit", "-q", "-m", "add\n\nBody line"]).unwrap();
    git.run(["remote", "add", "origin", "https://example.invalid/r.git"])
        .unwrap();
    git.run(["update-ref", "refs/remotes/origin/main", "HEAD"])
        .unwrap();
    git.run(["branch", "--set-upstream-to=origin/main", "main"])
        .unwrap();

    let open = |settings: Settings| {
        let dlg = log::open_for_test_with(wd.clone(), Vec::new(), Invocation::new("log"), settings)
            .unwrap();
        dlg.show().unwrap();
        let weak = dlg.as_weak();
        assert!(
            spin_until(move || weak
                .upgrade()
                .is_some_and(|d| !d.get_loading() && d.get_rows().row_count() >= 1)),
            "the Log loads"
        );
        dlg
    };

    // Defaults: the message pane uses Cascadia Code at 9 pt; the lists keep
    // their own font.
    let d = open(Settings::default());
    assert_eq!(d.get_message_font_family(), "Cascadia Code");
    assert_eq!(d.get_message_font_size(), 12.0);
    assert_eq!(d.get_list_font_family(), "");
    assert_eq!(d.get_list_font_size(), 0.0);
    assert_eq!(d.get_files_font_family(), "");
    d.hide().unwrap();
    drop(d);

    // LogFontName and LogFontSize, and both lists asked to use them.
    let mut s = Settings::default();
    s.set("LogFontName", "DejaVu Sans Mono");
    s.set("LogFontSize", 12);
    s.set_bool("LogFontForLogCtrl", true);
    s.set_bool("LogFontForFileListCtrl", true);
    let d = open(s);
    assert_eq!(d.get_message_font_family(), "DejaVu Sans Mono");
    assert_eq!(d.get_message_font_size(), 16.0);
    assert_eq!(d.get_list_font_family(), "DejaVu Sans Mono");
    assert_eq!(d.get_list_font_size(), 16.0);
    assert_eq!(d.get_files_font_family(), "DejaVu Sans Mono");
    assert_eq!(d.get_files_font_size(), 16.0);
    d.hide().unwrap();
    drop(d);

    // The commit's row: its chips and its message.
    let commit_row = |d: &koopagit_dialogs::LogDialog| {
        let rows = d.get_rows();
        let row = (0..rows.row_count())
            .filter_map(|i| rows.row_data(i))
            .find(|r| !r.wc)
            .unwrap();
        let chips: Vec<(String, bool)> = row
            .refs
            .iter()
            .map(|c| (c.name.to_string(), c.attached))
            .collect();
        (chips, row.message.to_string())
    };
    let d = open(Settings::default());
    assert!(!d.get_labels_right());
    assert_eq!(
        commit_row(&d),
        (
            vec![
                ("main".to_owned(), false),
                ("origin/main".to_owned(), false)
            ],
            "add".to_owned()
        )
    );
    d.hide().unwrap();
    drop(d);

    let mut s = Settings::default();
    s.set_bool("SymbolizeRefNames", true);
    s.set_bool("FullCommitMessageOnLogLine", true);
    s.set_bool("DrawTagsBranchesOnRightSide", true);
    let d = open(s);
    assert!(d.get_labels_right());
    assert_eq!(
        commit_row(&d),
        (
            vec![("main".to_owned(), false), ("↑/≡".to_owned(), true)],
            "add  Body line".to_owned()
        )
    );
    d.hide().unwrap();
}
