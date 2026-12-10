//! "Search log messages..." in the Rebase list and the RefLog: a small Find
//! box (the input box) in place of TortoiseGit's `CFindDlg`. OK selects the
//! next matching row and the box stays open, so OK again finds the next one.

/// The notice when no row matches.
pub const NO_MATCH: &str = "No matching entry found.";

/// The first row after `focused` whose text contains `needle` (ignoring
/// case), wrapping to the top once. `focused` itself is checked last.
pub fn find_next(rows: &[String], focused: Option<usize>, needle: &str) -> Option<usize> {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() || rows.is_empty() {
        return None;
    }
    let n = rows.len();
    let start = focused.map_or(0, |f| (f + 1) % n);
    (0..n)
        .map(|k| (start + k) % n)
        .find(|&r| rows[r].to_lowercase().contains(&needle))
}

/// Opens the Find box. `find` gets the typed text and selects the next match;
/// it returns `false` when no row matches.
pub fn open(find: impl Fn(&str) -> bool + 'static) {
    crate::prompt::text("Find", "Find what:", "", move |text: &str| {
        Some(if find(text) {
            String::new()
        } else {
            NO_MATCH.to_owned()
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_next_row_and_wraps() {
        let rows: Vec<String> = ["Fix bug", "add feature", "fix typo", "docs"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        assert_eq!(find_next(&rows, None, "FIX"), Some(0));
        assert_eq!(find_next(&rows, Some(0), "fix"), Some(2));
        assert_eq!(
            find_next(&rows, Some(2), "fix"),
            Some(0),
            "wraps to the top"
        );
        assert_eq!(
            find_next(&rows, Some(3), "docs"),
            Some(3),
            "the focused row last"
        );
        assert_eq!(find_next(&rows, Some(1), "nothing"), None);
        assert_eq!(find_next(&rows, Some(1), "  "), None);
        assert_eq!(find_next(&[], None, "x"), None);
    }
}
