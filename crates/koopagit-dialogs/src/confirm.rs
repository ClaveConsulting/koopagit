//! A question asked in a dialog's notice bar, waiting for its answer.
//!
//! TortoiseGit asks in a modal message box, so nothing can change while the
//! question is open. KoopaGit's dialogs stay usable, so a question has to be
//! withdrawn when something replaces it (another notice, a reload).

/// The text shown when a confirmed action no longer matches the repository.
pub const OUT_OF_DATE: &str = "The current view seems to be out of date. Please refresh, e.g. by pressing F5 and recheck the selection.";

/// At most one pending question and what to do when it is answered "yes".
#[derive(Debug)]
pub struct Confirm<T> {
    pending: Option<T>,
}

impl<T> Default for Confirm<T> {
    fn default() -> Self {
        Confirm { pending: None }
    }
}

impl<T> Confirm<T> {
    /// Stores the action for the question now on screen.
    pub fn ask(&mut self, pending: T) {
        self.pending = Some(pending);
    }

    /// Drops the pending action. Returns whether one was pending.
    pub fn withdraw(&mut self) -> bool {
        self.pending.take().is_some()
    }

    /// Takes the pending action. It is handed back only for button 0.
    pub fn answer(&mut self, button: i32) -> Option<T> {
        let pending = self.pending.take();
        if button == 0 { pending } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_zero_returns_the_action_once() {
        let mut c = Confirm::default();
        c.ask("delete");
        assert_eq!(c.answer(0), Some("delete"));
        assert_eq!(c.answer(0), None);
    }

    #[test]
    fn other_buttons_return_nothing_and_clear() {
        let mut c = Confirm::default();
        c.ask("delete");
        assert_eq!(c.answer(1), None);
        assert_eq!(c.answer(0), None);
    }

    #[test]
    fn an_unrelated_notice_withdraws_the_question() {
        let mut c = Confirm::default();
        c.ask("delete");
        assert!(c.withdraw());
        // "OK" (button 0) on the unrelated notice runs nothing.
        assert_eq!(c.answer(0), None);
    }

    #[test]
    fn withdraw_reports_whether_a_question_was_pending() {
        let mut c: Confirm<&str> = Confirm::default();
        assert!(!c.withdraw());
        c.ask("x");
        assert!(c.withdraw());
        assert!(!c.withdraw());
    }

    #[test]
    fn a_new_question_replaces_the_old_one() {
        let mut c = Confirm::default();
        c.ask("a");
        c.ask("b");
        assert_eq!(c.answer(0), Some("b"));
    }
}
