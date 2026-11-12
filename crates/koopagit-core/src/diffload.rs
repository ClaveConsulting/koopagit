//! What the built-in diff pane shows for one file: aligned display lines and
//! difference blocks, or a one-line placeholder.

pub use crate::compare::Content;
use crate::compare::MAX_DIFF_LINES;
use crate::diff::{
    AlignedRow, DiffOptions, RowKind, Segments, align, diff_lines, difference_blocks, display_line,
    row_segments, split_lines,
};

pub const BINARY_TEXT: &str = "Binary files differ. Press Enter to open them in KoopaGitMerge.";
pub const TOO_LARGE_TEXT: &str = "This file is too large for the built-in diff (over 1 MB or 20,000 lines). Press Enter to open it in KoopaGitMerge.";
pub const SUBMODULE_TEXT: &str = "Submodule entry. Press Enter to open it.";

/// One file's side-by-side diff, ready for the pane.
#[derive(Debug, Clone, Default)]
pub struct FileDiff {
    /// Display lines (`display_line` applied).
    pub left: Vec<String>,
    pub right: Vec<String>,
    pub rows: Vec<AlignedRow>,
    /// Changed character ranges per row (char indices into the display
    /// lines); `Some` for `Changed` rows.
    pub segments: Vec<Option<Segments>>,
    /// Start row of every block of differences.
    pub blocks: Vec<usize>,
    /// Shown instead of the rows when set.
    pub placeholder: Option<&'static str>,
}

fn placeholder(text: &'static str) -> FileDiff {
    FileDiff {
        placeholder: Some(text),
        ..FileDiff::default()
    }
}

/// Diffs two sides of one file. Line endings are always ignored.
pub fn file_diff(old: &Content, new: &Content, opts: &DiffOptions) -> FileDiff {
    let sides = [old, new];
    if sides.iter().any(|c| matches!(c, Content::Submodule)) {
        return placeholder(SUBMODULE_TEXT);
    }
    if sides.iter().any(|c| matches!(c, Content::Binary)) {
        return placeholder(BINARY_TEXT);
    }
    if sides.iter().any(|c| matches!(c, Content::TooLarge)) {
        return placeholder(TOO_LARGE_TEXT);
    }
    let text = |c: &Content| match c {
        Content::Text(t) => t.clone(),
        _ => String::new(),
    };
    let (a_text, b_text) = (text(old), text(new));
    let (a, b) = (split_lines(&a_text), split_lines(&b_text));
    if a.len() > MAX_DIFF_LINES || b.len() > MAX_DIFF_LINES {
        return placeholder(TOO_LARGE_TEXT);
    }
    let opts = DiffOptions {
        ignore_eol: true,
        ..*opts
    };
    let rows = align(&diff_lines(&a, &b, &opts), &a, &b);
    let left: Vec<String> = a.iter().map(|l| display_line(l)).collect();
    let right: Vec<String> = b.iter().map(|l| display_line(l)).collect();
    FileDiff {
        segments: row_segments(&rows, &left, &right),
        left,
        right,
        blocks: difference_blocks(&rows),
        rows,
        placeholder: None,
    }
}

/// `(added, removed)` lines; `None` when the file shows a placeholder.
pub fn line_stats(d: &FileDiff) -> Option<(u32, u32)> {
    if d.placeholder.is_some() {
        return None;
    }
    let (mut added, mut removed) = (0, 0);
    for r in &d.rows {
        match r.kind {
            RowKind::Equal => {}
            RowKind::Added => added += 1,
            RowKind::Removed => removed += 1,
            RowKind::Changed => {
                added += 1;
                removed += 1;
            }
        }
    }
    Some((added, removed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::RowKind;

    #[test]
    fn crlf_against_lf_is_identical() {
        let d = file_diff(
            &Content::Text("a\r\nb\r\n".into()),
            &Content::Text("a\nb\n".into()),
            &DiffOptions::default(),
        );
        assert!(d.blocks.is_empty());
        assert!(d.left.iter().all(|l| !l.contains('\r')));
        assert_eq!(d.left, ["a", "b"]);
    }

    #[test]
    fn latin1_renders_lossily_not_as_binary() {
        let d = file_diff(
            &Content::Text("bl\u{FFFD}\n".into()),
            &Content::Text("bl\u{FFFD}x\n".into()),
            &DiffOptions::default(),
        );
        assert_eq!(d.placeholder, None);
        assert_eq!(d.rows.len(), 1);
    }

    #[test]
    fn added_file_is_all_additions() {
        let d = file_diff(
            &Content::Missing,
            &Content::Text("x\ny\n".into()),
            &DiffOptions::default(),
        );
        assert_eq!(line_stats(&d), Some((2, 0)));
        assert!(d.rows.iter().all(|r| r.kind == RowKind::Added));
        assert_eq!(d.blocks, [0]);
    }

    #[test]
    fn deleted_file_is_all_removals() {
        let d = file_diff(
            &Content::Text("x\n".into()),
            &Content::Missing,
            &DiffOptions::default(),
        );
        assert_eq!(line_stats(&d), Some((0, 1)));
    }

    #[test]
    fn placeholders() {
        let t = Content::Text("x".into());
        assert_eq!(
            file_diff(&Content::Binary, &t, &Default::default()).placeholder,
            Some(BINARY_TEXT)
        );
        assert_eq!(
            file_diff(&t, &Content::TooLarge, &Default::default()).placeholder,
            Some(TOO_LARGE_TEXT)
        );
        let many = Content::Text("l\n".repeat(20_001));
        assert_eq!(
            file_diff(&many, &t, &Default::default()).placeholder,
            Some(TOO_LARGE_TEXT)
        );
        assert_eq!(
            file_diff(
                &Content::Submodule,
                &Content::Submodule,
                &Default::default()
            )
            .placeholder,
            Some(SUBMODULE_TEXT)
        );
        assert_eq!(
            line_stats(&file_diff(&Content::Binary, &t, &Default::default())),
            None
        );
    }
}
