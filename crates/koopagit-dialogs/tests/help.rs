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
