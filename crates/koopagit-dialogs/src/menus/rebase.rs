//! Rebase dialog commit list: the Space key's action cycle. The menu itself
//! is the shared log-list menu with the rebase mask (`menus::log`).

/// Space cycles Pick → Skip → Edit → Squash → Pick; on the bottom row Edit
/// goes straight back to Pick (`RebaseDlg::PreTranslateMessage`).
/// Actions: 0 pick, 1 squash, 2 edit, 3 skip.
pub fn cycle_action(action: i32, is_bottom: bool) -> i32 {
    match action {
        0 => 3,
        3 => 2,
        2 if is_bottom => 0,
        2 => 1,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_cycles_actions() {
        assert_eq!(cycle_action(0, false), 3);
        assert_eq!(cycle_action(3, false), 2);
        assert_eq!(cycle_action(2, false), 1);
        assert_eq!(cycle_action(1, false), 0);
        assert_eq!(cycle_action(2, true), 0);
    }
}
