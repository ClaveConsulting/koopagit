//! The Log's filter menu: field choices are saved in `SelectedLogFilters`
//! (keeping bits no field shows), "Toggle filters" and "All", the
//! `/findtype` and `/findregex` switches that save nothing, and the Tag Info
//! field (one test per binary: the testing backend's event loop can be set up
//! once per process).

mod common;

use std::path::Path;

use common::*;
use koopagit_core::git_cli::Git;
use koopagit_core::launcher::Invocation;
use koopagit_core::settings::Settings;
use koopagit_dialogs::{LogDialog, log};
use slint::{ComponentHandle, Model};

fn commit(git: &Git, name: &str, text: &str, msg: &str) {
    std::fs::write(git.workdir().join(name), text).unwrap();
    git.run(["add", "-A"]).unwrap();
    git.run(["commit", "-q", "-m", msg]).unwrap();
}

/// The messages of the shown rows that are not the working-tree row.
fn commits(d: &LogDialog) -> Vec<String> {
    let rows = d.get_rows();
    (0..rows.row_count())
        .filter_map(|i| rows.row_data(i))
        .filter(|r| !r.wc)
        .map(|r| r.message.to_string())
        .collect()
}

/// Waits until the Log shows exactly the commits `want`.
fn wait_for(dlg: &LogDialog, want: &[&str], what: &str) {
    let weak = dlg.as_weak();
    let want_owned: Vec<String> = want.iter().map(|s| s.to_string()).collect();
    let held = spin_until(move || {
        weak.upgrade()
            .is_some_and(|d| !d.get_loading() && commits(&d) == want_owned)
    });
    assert!(held, "{what}: shows {want:?}, got {:?}", commits(dlg));
}

/// The ticked fields, in the menu's order.
fn ticked(d: &LogDialog) -> [bool; 9] {
    [
        d.get_filter_subject(),
        d.get_filter_messages(),
        d.get_filter_paths(),
        d.get_filter_authors(),
        d.get_filter_emails(),
        d.get_filter_sha(),
        d.get_filter_refs(),
        d.get_filter_tag_info(),
        d.get_filter_notes(),
    ]
}

fn open(workdir: &Path, invocation: Invocation, settings: &Path) -> LogDialog {
    let dlg = log::open_for_test_with(
        workdir.to_owned(),
        Vec::new(),
        invocation,
        Settings::load(settings).unwrap(),
    )
    .unwrap();
    dlg.show().unwrap();
    dlg
}

#[test]
fn filter_menu_saves_fields_and_switches_save_nothing() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let dir = tempfile::tempdir().unwrap();
    let wd = dir.path().to_owned();
    let git = Git::new(&wd);
    git.run(["init", "-q", "-b", "main"]).unwrap();
    git.run(["config", "user.name", "T"]).unwrap();
    git.run(["config", "user.email", "t@example.com"]).unwrap();
    commit(&git, "a.txt", "1\n", "first");
    git.run(["tag", "-a", "v1", "-m", "release xyzzy"]).unwrap();
    commit(&git, "a.txt", "2\n", "second");
    git.run(["tag", "light"]).unwrap();

    let cfg = tempfile::tempdir().unwrap();
    let path = cfg.path().join("settings.ini");
    let saved = |key: &str| Settings::load(&path).unwrap().get(key).map(str::to_owned);
    {
        let mut s = Settings::load(&path).unwrap();
        s.set("SelectedLogFilters", 0x20u32 | 0x1 | 0x4);
        s.save().unwrap();
    }

    // The saved fields; Bug-IDs (0x20) has no tick.
    let dlg = open(&wd, Invocation::new("log"), &path);
    wait_for(&dlg, &["second", "first"], "loaded");
    assert_eq!(
        ticked(&dlg),
        [false, true, false, true, false, false, false, false, false]
    );
    // A field click saves at once and keeps the Bug-IDs bit.
    dlg.set_filter_sha(true);
    dlg.invoke_filter_field_clicked();
    assert_eq!(saved("SelectedLogFilters").as_deref(), Some("45"));
    // "Toggle filters" inverts every bit up to 0xFFFF.
    dlg.invoke_filter_toggle_fields();
    assert_eq!(
        ticked(&dlg),
        [true, false, true, false, true, false, true, true, true]
    );
    assert_eq!(
        saved("SelectedLogFilters").as_deref(),
        Some((!45u32 & 0xFFFF).to_string().as_str())
    );
    // "All" ticks every field.
    dlg.invoke_filter_all_fields();
    assert_eq!(ticked(&dlg), [true; 9]);
    assert_eq!(saved("SelectedLogFilters").as_deref(), Some("65535"));

    // Tag Info matches an annotated tag's message, not a lightweight tag.
    dlg.set_filter_text("xyzzy".into());
    dlg.invoke_filter_changed();
    wait_for(&dlg, &["first"], "tag message");
    dlg.set_filter_tag_info(false);
    dlg.invoke_filter_field_clicked();
    wait_for(&dlg, &[], "Tag Info unticked");
    drop(dlg);

    // `/findtype:4` ticks only Authors and `/findregex` turns regex on;
    // neither is saved, not even while typing.
    let mut s = Settings::load(&path).unwrap();
    s.remove("SelectedLogFilters");
    s.save().unwrap();
    let dlg = open(
        &wd,
        Invocation::new("log")
            .with("findtype", "4")
            .with("findregex", "")
            .with("findstring", "^T$"),
        &path,
    );
    assert_eq!(
        ticked(&dlg),
        [false, false, false, true, false, false, false, false, false]
    );
    assert!(dlg.get_filter_regex());
    wait_for(&dlg, &["second", "first"], "author regex");
    dlg.set_filter_text("^X$".into());
    dlg.invoke_filter_edited();
    wait_for(&dlg, &[], "typed");
    assert_eq!(saved("SelectedLogFilters"), None);
    assert_eq!(saved("UseRegexFilter"), None);
    // A click on "Case-sensitive" saves only that option.
    dlg.set_filter_case(true);
    dlg.invoke_filter_edited();
    assert_eq!(saved("FilterCaseSensitively").as_deref(), Some("1"));
    assert_eq!(saved("UseRegexFilter"), None);
    dlg.set_filter_case(false);
    dlg.invoke_filter_edited();
    drop(dlg);

    // `/findtext` after a saved regex choice turns it off, unsaved;
    // `/findtype:0` is every field.
    let mut s = Settings::load(&path).unwrap();
    s.set_bool("UseRegexFilter", true);
    s.save().unwrap();
    let dlg = open(
        &wd,
        Invocation::new("log")
            .with("findtext", "")
            .with("findtype", "0"),
        &path,
    );
    assert!(!dlg.get_filter_regex());
    assert_eq!(ticked(&dlg), [true; 9]);
    dlg.set_filter_text("sec".into());
    dlg.invoke_filter_edited();
    wait_for(&dlg, &["second"], "plain text");
    assert_eq!(saved("UseRegexFilter").as_deref(), Some("1"));
    assert_eq!(saved("SelectedLogFilters"), None);
}
