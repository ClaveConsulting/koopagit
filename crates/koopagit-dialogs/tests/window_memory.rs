//! Window size/position memory (`window::run`/`window::show`).

mod common;

use std::sync::{Mutex, MutexGuard};

use common::*;
use koopagit_dialogs::*;
use slint::ComponentHandle;

static ENV: Mutex<()> = Mutex::new(());

/// Points `KOOPAGIT_SETTINGS` at a temp file holding `pairs` while the guard lives.
fn settings_env(pairs: &[(&str, &str)]) -> (MutexGuard<'static, ()>, tempfile::TempDir) {
    let lock = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.ini");
    let mut s = koopagit_core::settings::Settings::load(&path).unwrap();
    for (k, v) in pairs {
        s.set(k, v);
    }
    s.save().unwrap();
    // SAFETY: every test touching the variable holds `ENV`.
    unsafe { std::env::set_var("KOOPAGIT_SETTINGS", &path) };
    (lock, dir)
}

#[test]
fn restore_plan_ignores_garbage() {
    assert_eq!(koopagit_dialogs::window::restore_plan(Some("junk")), None);
    assert_eq!(koopagit_dialogs::window::restore_plan(None), None);
    assert_eq!(
        koopagit_dialogs::window::restore_plan(Some("5,6,900,700,0"))
            .unwrap()
            .size,
        (900, 700)
    );
}

#[test]
fn show_applies_saved_size_and_extras() {
    let _g = settings_env(&[
        (r"TortoiseProc\ResizableState\FileDiffDlg", "5,6,900,700,0"),
        (r"TortoiseProc\ResizableState\FileDiffDlg\ListWidth", "321"),
    ]);
    init();
    let dlg = FileDiffDialog::new().unwrap();
    let weak = dlg.as_weak();
    window::show_with(
        &dlg,
        window::names::FILE_DIFF,
        vec![window::Extra::length(
            "ListWidth",
            {
                let w = weak.clone();
                move || w.upgrade().unwrap().get_list_width()
            },
            move |v| weak.upgrade().unwrap().set_list_width(v),
        )],
    )
    .unwrap();
    assert_eq!(
        dlg.window()
            .size()
            .to_logical(dlg.window().scale_factor())
            .width as u32,
        900
    );
    assert_eq!(dlg.get_list_width(), 321.0);
}

#[test]
fn garbage_geometry_still_opens_at_default_size() {
    let _g = settings_env(&[
        (r"TortoiseProc\ResizableState\FileDiffDlg", "bogus"),
        (r"TortoiseProc\ResizableState\FileDiffDlg\ListWidth", "x"),
    ]);
    init();
    let dlg = FileDiffDialog::new().unwrap();
    let weak = dlg.as_weak();
    window::show_with(
        &dlg,
        window::names::FILE_DIFF,
        vec![window::Extra::length(
            "ListWidth",
            {
                let w = weak.clone();
                move || w.upgrade().unwrap().get_list_width()
            },
            move |v| weak.upgrade().unwrap().set_list_width(v),
        )],
    )
    .unwrap();
    assert!(dlg.window().is_visible());
    assert_eq!(dlg.get_list_width(), 360.0);
}

#[test]
fn hiding_a_shown_window_saves_its_geometry() {
    let (_g, dir) = settings_env(&[]);
    init();
    let dlg = FileDiffDialog::new().unwrap();
    window::show(&dlg, window::names::FILE_DIFF).unwrap();
    dlg.window()
        .set_size(slint::LogicalSize::new(1000.0, 650.0));
    dlg.hide().unwrap();
    window::save_now(&dlg);
    let s = koopagit_core::settings::Settings::load(&dir.path().join("settings.ini")).unwrap();
    let g = koopagit_dialogs::geometry::Geometry::parse(
        s.get(r"TortoiseProc\ResizableState\FileDiffDlg").unwrap(),
    )
    .unwrap();
    assert_eq!(g.size, (1000, 650));
}
