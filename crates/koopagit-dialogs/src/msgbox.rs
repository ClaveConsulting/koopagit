//! Stand-alone message boxes (`CMessageBox`), shown before or after a dialog.

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::MessageBox;

/// Splits a Win32 caption into its display text and lower-case `&` access
/// letter (`&&` is a literal `&`).
pub fn split_mnemonic(caption: &str) -> (String, Option<char>) {
    let mut text = String::with_capacity(caption.len());
    let mut key = None;
    let mut chars = caption.chars();
    while let Some(c) = chars.next() {
        if c != '&' {
            text.push(c);
            continue;
        }
        match chars.next() {
            Some('&') => text.push('&'),
            Some(n) => {
                if key.is_none() {
                    key = n.to_lowercase().next();
                }
                text.push(n);
            }
            None => {}
        }
    }
    (text, key)
}

/// The upstream caption of a message-box button. Callers may pass `&`
/// captions; plain ones get the access key TortoiseGit's string table gives
/// them (IDS_MSGBOX_*, IDS_*BUTTON). OK and Cancel have none.
fn upstream_caption(label: &str) -> String {
    const FIRST_LETTER: [&str; 13] = [
        "Yes",
        "No",
        "Abort",
        "Retry",
        "Ignore",
        "Continue",
        "Remove",
        "Stash",
        "Proceed",
        "Skip",
        "Merge",
        "Rebase",
        "Try Again",
    ];
    if !label.contains('&') && FIRST_LETTER.contains(&label) {
        format!("&{label}")
    } else {
        label.to_owned()
    }
}

/// The button Escape answers. CMessageBox maps Escape to the "negative" button
/// (Cancel, else Abort, else No); a lone OK button closes. -1 = none.
pub fn cancel_index(labels: &[String]) -> i32 {
    let find = |name: &str| labels.iter().position(|l| l.eq_ignore_ascii_case(name));
    find("Cancel")
        .or_else(|| find("Abort"))
        .or_else(|| find("No"))
        .or((labels.len() == 1).then_some(0))
        .map_or(-1, |i| i as i32)
}

/// Fills a message box: title, text, the buttons with their access keys, the
/// default (Enter) button — upstream's `MB_DEFBUTTONn` / `CMessageBox::Show`
/// `nDef`, 0-based here —, the Escape button, and Ctrl+C / Ctrl+Insert
/// copying the text.
pub fn configure(dlg: &MessageBox, title: &str, text: &str, buttons: &[&str], default: usize) {
    dlg.set_dialog_title(title.into());
    dlg.set_default_button(default.min(buttons.len().saturating_sub(1)) as i32);
    dlg.set_text(text.into());
    let (labels, keys): (Vec<String>, Vec<SharedString>) = buttons
        .iter()
        .map(|b| {
            let (label, key) = split_mnemonic(&upstream_caption(b));
            (label, key.map(String::from).unwrap_or_default().into())
        })
        .unzip();
    dlg.set_cancel_button(cancel_index(&labels));
    let labels: Vec<SharedString> = labels.into_iter().map(Into::into).collect();
    dlg.set_buttons(ModelRc::new(VecModel::from(labels)));
    dlg.set_button_keys(ModelRc::new(VecModel::from(keys)));
    let text = text.to_owned();
    dlg.on_copy_text(move || {
        crate::clipboard::copy(&text);
    });
}

/// Shows a message box and returns the index of the clicked button, or `None`
/// if the window was closed. `default` is the button Enter answers. With
/// `check` the second value is the checkbox state.
pub fn ask_with_check(
    title: &str,
    text: &str,
    buttons: &[&str],
    default: usize,
    check: Option<&str>,
) -> (Option<usize>, bool) {
    let Ok(dlg) = MessageBox::new() else {
        eprintln!("{title}: {text}");
        #[cfg(target_os = "linux")]
        if let Some(hint) = crate::platform::linux::hint(text) {
            eprintln!("{hint}");
        }
        return (None, false);
    };
    configure(&dlg, title, text, buttons, default);
    dlg.set_check_text(check.unwrap_or_default().into());
    let choice = std::rc::Rc::new(std::cell::Cell::new(None));
    {
        let choice = choice.clone();
        let weak = dlg.as_weak();
        dlg.on_clicked(move |i| {
            choice.set(Some(i as usize));
            if let Some(d) = weak.upgrade() {
                let _ = d.hide();
            }
        });
    }
    crate::window::prepare(&dlg);
    let _ = dlg.run();
    (choice.get(), dlg.get_checked())
}

pub fn ask(title: &str, text: &str, buttons: &[&str]) -> Option<usize> {
    ask_default(title, text, buttons, 0)
}

/// [`ask`] with `default` (0-based) as the Enter button.
pub fn ask_default(title: &str, text: &str, buttons: &[&str], default: usize) -> Option<usize> {
    ask_with_check(title, text, buttons, default, None).0
}

pub fn info(title: &str, text: &str) {
    ask(title, text, &["OK"]);
}

pub fn error(title: &str, text: &str) {
    ask(title, text, &["OK"]);
}

/// Non-blocking message box for use inside another dialog's event loop:
/// `on_answer` receives the clicked button index (`None` if closed).
pub fn ask_async(
    title: &str,
    text: &str,
    buttons: &[&str],
    on_answer: impl FnOnce(Option<usize>) + 'static,
) {
    ask_async_default(title, text, buttons, 0, on_answer);
}

/// [`ask_async`] with `default` (0-based) as the Enter button.
pub fn ask_async_default(
    title: &str,
    text: &str,
    buttons: &[&str],
    default: usize,
    on_answer: impl FnOnce(Option<usize>) + 'static,
) {
    ask_async_with_check(title, text, buttons, default, None, move |a, _| {
        on_answer(a)
    });
}

/// The non-blocking [`ask_with_check`]: `on_answer` receives the clicked
/// button (`None` if closed) and the check box state.
pub fn ask_async_with_check(
    title: &str,
    text: &str,
    buttons: &[&str],
    default: usize,
    check: Option<&str>,
    on_answer: impl FnOnce(Option<usize>, bool) + 'static,
) {
    let Ok(dlg) = MessageBox::new() else {
        on_answer(None, false);
        return;
    };
    crate::window::apply_theme(&dlg);
    configure(&dlg, title, text, buttons, default);
    dlg.set_check_text(check.unwrap_or_default().into());
    type OnAnswer = Box<dyn FnOnce(Option<usize>, bool)>;
    let answer = std::rc::Rc::new(std::cell::RefCell::new(Some(
        Box::new(on_answer) as OnAnswer
    )));
    {
        let answer = answer.clone();
        let weak = dlg.as_weak();
        dlg.on_clicked(move |i| {
            let checked = weak.upgrade().is_some_and(|d| {
                let _ = d.hide();
                d.get_checked()
            });
            if let Some(f) = answer.borrow_mut().take() {
                f(Some(i as usize), checked);
            }
        });
    }
    {
        let answer = answer.clone();
        let weak = dlg.as_weak();
        dlg.window().on_close_requested(move || {
            let checked = weak.upgrade().is_some_and(|d| d.get_checked());
            if let Some(f) = answer.borrow_mut().take() {
                f(None, checked);
            }
            slint::CloseRequestResponse::HideWindow
        });
    }
    if dlg.show().is_ok() {
        crate::keep_alive(dlg);
    }
}

/// The check box of a remembered question (`IDS_MSGBOX_DONOTSHOWAGAIN`).
pub const DONT_SHOW_AGAIN: &str = "Don't show this message again";

/// A question whose answer `CMessageBox::ShowCheck` can remember.
pub struct Remembered<'a> {
    /// Root-level settings key the answer is stored under.
    pub key: &'a str,
    pub text: &'a str,
    pub buttons: &'a [&'a str],
    /// The value stored for each button (`IDYES` 6 / `IDNO` 7, `IDOK` 1, or 1 to 3).
    pub values: &'a [u32],
    pub default: usize,
}

/// The button a stored `value` stands for; 0 (or an unknown value) is none.
pub fn remembered_button(values: &[u32], value: u32) -> Option<usize> {
    if value == 0 {
        return None;
    }
    values.iter().position(|v| *v == value)
}

/// The value to store for `button` when the box was ticked.
pub fn value_to_store(values: &[u32], button: Option<usize>, checked: bool) -> Option<u32> {
    if !checked {
        return None;
    }
    values.get(button?).copied()
}

/// Asks `q` without blocking, unless an answer is stored under its key: then
/// `on_answer` gets that button at once. A ticked box stores the answer.
pub fn ask_remembered(q: Remembered<'_>, on_answer: impl FnOnce(Option<usize>) + 'static) {
    let settings = koopagit_core::settings::Settings::load_default();
    if let Some(i) = remembered_button(q.values, settings.dword(q.key, 0)) {
        on_answer(Some(i));
        return;
    }
    let key = q.key.to_owned();
    let values = q.values.to_vec();
    ask_async_with_check(
        "KoopaGit",
        q.text,
        q.buttons,
        q.default,
        Some(DONT_SHOW_AGAIN),
        move |button, checked| {
            if let Some(v) = value_to_store(&values, button, checked) {
                store_answer(&key, v);
            }
            on_answer(button);
        },
    );
}

/// Writes one root-level answer to the settings file.
pub fn store_answer(key: &str, value: u32) {
    let mut settings = koopagit_core::settings::Settings::load_default();
    settings.set(key, value);
    if let Err(e) = settings.save_where(|k| k == key) {
        eprintln!("koopagit: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mnemonics_and_escape_button() {
        assert_eq!(
            split_mnemonic("Pus&h..."),
            ("Push...".to_owned(), Some('h'))
        );
        assert_eq!(
            split_mnemonic("Fetch && Re&base"),
            ("Fetch & Rebase".to_owned(), Some('b'))
        );
        assert_eq!(split_mnemonic("OK"), ("OK".to_owned(), None));
        assert_eq!(upstream_caption("Yes"), "&Yes");
        assert_eq!(upstream_caption("OK"), "OK");
        let labels = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(cancel_index(&labels(&["Yes", "No"])), 1);
        assert_eq!(cancel_index(&labels(&["Yes", "No", "Cancel"])), 2);
        assert_eq!(cancel_index(&labels(&["Merge", "Rebase", "Abort"])), 2);
        assert_eq!(cancel_index(&labels(&["OK"])), 0);
        assert_eq!(cancel_index(&labels(&["Commit", "Push"])), -1);
    }

    #[test]
    fn remembered_values() {
        let yes_no = [6, 7];
        assert_eq!(remembered_button(&yes_no, 6), Some(0));
        assert_eq!(remembered_button(&yes_no, 7), Some(1));
        assert_eq!(remembered_button(&yes_no, 0), None);
        assert_eq!(remembered_button(&yes_no, 1), None);
        assert_eq!(remembered_button(&[1, 2, 3], 3), Some(2));
        assert_eq!(value_to_store(&yes_no, Some(1), true), Some(7));
        assert_eq!(value_to_store(&yes_no, Some(0), false), None);
        assert_eq!(value_to_store(&yes_no, None, true), None);
        assert_eq!(value_to_store(&[1], Some(0), true), Some(1));
    }
}
