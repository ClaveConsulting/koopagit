//! What the built-in diff pane shows for one file: aligned display lines and
//! difference blocks, or a one-line placeholder.

use std::collections::BTreeSet;

pub use crate::compare::Content;
use crate::compare::MAX_DIFF_LINES;
use crate::diff::{
    AlignedRow, DiffOptions, RowKind, Segments, align, diff_lines, difference_blocks, display_line,
    raw_line, row_segments, split_lines,
};
use crate::linecols::{LONG_LINE_COLS, Line, LineCols};

pub const BINARY_TEXT: &str = "Binary files differ. Press Enter to open them in KoopaGitMerge.";
pub const TOO_LARGE_TEXT: &str = "This file is too large for the built-in diff (over 1 MB or 20,000 lines). Press Enter to open it in KoopaGitMerge.";
pub const SUBMODULE_TEXT: &str = "Submodule entry. Press Enter to open it.";

/// One file's side-by-side diff, ready for the pane.
#[derive(Debug, Clone, Default)]
pub struct FileDiff {
    /// Display lines (`display_line` applied).
    pub left: Vec<String>,
    pub right: Vec<String>,
    /// `raw_line` per line (tabs kept, `\r` dropped); empty for placeholders.
    pub raw_left: Vec<String>,
    pub raw_right: Vec<String>,
    pub rows: Vec<AlignedRow>,
    /// Changed character ranges per row (char indices into the display
    /// lines); `Some` for `Changed` rows.
    pub segments: Vec<Option<Segments>>,
    /// Start row of every block of differences.
    pub blocks: Vec<usize>,
    /// Shown instead of the rows when set.
    pub placeholder: Option<&'static str>,
    /// The index of every long line, for bounded-cost caret moves and
    /// drawing.
    pub long_lines: LongLines,
}

/// One indexed line of a side: its line number and the index of its raw
/// and display text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LongLine {
    pub line: usize,
    pub raw: LineCols,
    pub display: LineCols,
}

/// Per side, the lines whose raw or display text is over `LONG_LINE_COLS`
/// bytes, sorted by line number. Other lines are short enough to walk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LongLines {
    pub left: Vec<LongLine>,
    pub right: Vec<LongLine>,
}

impl LongLines {
    /// Indexes the long lines of both sides (`raw_*` and display `*` lines,
    /// one per line).
    pub fn build(
        raw_left: &[String],
        raw_right: &[String],
        left: &[String],
        right: &[String],
    ) -> Self {
        let side = |raw: &[String], shown: &[String]| -> Vec<LongLine> {
            raw.iter()
                .zip(shown)
                .enumerate()
                .filter(|(_, (r, d))| r.len() > LONG_LINE_COLS || d.len() > LONG_LINE_COLS)
                .map(|(line, (r, d))| LongLine {
                    line,
                    raw: LineCols::new(r),
                    display: LineCols::new(d),
                })
                .collect()
        };
        LongLines {
            left: side(raw_left, left),
            right: side(raw_right, right),
        }
    }

    /// The index of line `line` of side `side` (0 left, 1 right).
    pub fn get(&self, side: usize, line: usize) -> Option<&LongLine> {
        let v = if side == 0 { &self.left } else { &self.right };
        v.binary_search_by_key(&line, |l| l.line)
            .ok()
            .map(|i| &v[i])
    }
}

impl FileDiff {
    /// The raw line `idx` of side `side` (0 left, 1 right), with its index.
    pub fn raw_line_at(&self, side: usize, idx: usize) -> Option<Line<'_>> {
        let lines = if side == 0 {
            &self.raw_left
        } else {
            &self.raw_right
        };
        Some(Line {
            text: lines.get(idx)?,
            cols: self.long_lines.get(side, idx).map(|l| &l.raw),
        })
    }

    /// The display line `idx` of side `side`, with its index.
    pub fn shown_line_at(&self, side: usize, idx: usize) -> Option<Line<'_>> {
        let lines = if side == 0 { &self.left } else { &self.right };
        Some(Line {
            text: lines.get(idx)?,
            cols: self.long_lines.get(side, idx).map(|l| &l.display),
        })
    }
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
    let raw_left: Vec<String> = a.iter().map(|l| raw_line(l)).collect();
    let raw_right: Vec<String> = b.iter().map(|l| raw_line(l)).collect();
    FileDiff {
        segments: row_segments(&rows, &left, &right),
        long_lines: LongLines::build(&raw_left, &raw_right, &left, &right),
        raw_left,
        raw_right,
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

/// Unchanged lines kept visible next to each change when folding.
pub const CONTEXT_LINES: usize = 3;
/// Fewest hidden lines worth a fold bar; shorter runs stay open.
pub const MIN_FOLD: usize = 4;

/// One row of the pane's view: a row of `FileDiff::rows`, or a bar standing
/// for `count` hidden unchanged rows from `first`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewRow {
    Row(usize),
    Fold { first: usize, count: usize },
}

/// Collapses runs of Equal rows keeping CONTEXT_LINES next to each change;
/// `expanded` holds Fold.first values to keep open. A file without changes is
/// shown whole: there is nothing to keep context for.
pub fn fold(rows: &[AlignedRow], whole_file: bool, expanded: &BTreeSet<usize>) -> Vec<ViewRow> {
    let n = rows.len();
    let equal = |i: usize| rows[i].kind == RowKind::Equal;
    if whole_file || (0..n).all(equal) {
        return (0..n).map(ViewRow::Row).collect();
    }
    let mut out = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        if !equal(i) {
            out.push(ViewRow::Row(i));
            i += 1;
            continue;
        }
        let start = i;
        while i < n && equal(i) {
            i += 1;
        }
        let head = if start == 0 { 0 } else { CONTEXT_LINES };
        let tail = if i == n { 0 } else { CONTEXT_LINES };
        let count = (i - start).saturating_sub(head + tail);
        let first = start + head;
        if count >= MIN_FOLD && !expanded.contains(&first) {
            out.extend((start..first).map(ViewRow::Row));
            out.push(ViewRow::Fold { first, count });
            out.extend((first + count..i).map(ViewRow::Row));
        } else {
            out.extend((start..i).map(ViewRow::Row));
        }
    }
    out
}

/// A run of differences on the overview ruler, as fractions of the file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    pub start: f32,
    pub len: f32,
    pub kind: RowKind,
}

/// One mark per run of same-kind non-Equal rows.
pub fn ruler_marks(rows: &[AlignedRow]) -> Vec<Mark> {
    let n = rows.len() as f32;
    let mut out = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        let kind = rows[i].kind;
        let start = i;
        while i < rows.len() && rows[i].kind == kind {
            i += 1;
        }
        if kind != RowKind::Equal {
            out.push(Mark {
                start: start as f32 / n,
                len: (i - start) as f32 / n,
                kind,
            });
        }
    }
    out
}

/// Where diff row `row` is in `view`: `Ok` with its index, or `Err` with the
/// index of the fold hiding it. `None` past the end.
pub fn locate(view: &[ViewRow], row: usize) -> Option<Result<usize, usize>> {
    let i = view
        .binary_search_by(|v| match *v {
            ViewRow::Row(k) => k.cmp(&row),
            ViewRow::Fold { first, count } => {
                if row < first {
                    std::cmp::Ordering::Greater
                } else if row >= first + count {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            }
        })
        .ok()?;
    Some(match view[i] {
        ViewRow::Row(_) => Ok(i),
        ViewRow::Fold { .. } => Err(i),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn raw_lines_keep_tabs_and_drop_cr() {
        let d = file_diff(
            &Content::Text("\ta\r\nb\n".into()),
            &Content::Text("\ta\n".into()),
            &DiffOptions::default(),
        );
        assert_eq!(d.raw_left, ["\ta", "b"]);
        assert_eq!(d.raw_right, ["\ta"]);
        assert_eq!(d.left, ["    a", "b"]);
        assert!(
            file_diff(&Content::Binary, &Content::Binary, &DiffOptions::default())
                .raw_left
                .is_empty()
        );
    }

    #[test]
    fn folds_long_unchanged_runs_with_context() {
        // 20 equal, 1 changed, 20 equal
        let rows: Vec<AlignedRow> = (0..41)
            .map(|i| AlignedRow {
                left: Some(i),
                right: Some(i),
                kind: if i == 20 {
                    RowKind::Changed
                } else {
                    RowKind::Equal
                },
            })
            .collect();
        let v = fold(&rows, false, &BTreeSet::new());
        assert_eq!(
            v.first(),
            Some(&ViewRow::Fold {
                first: 0,
                count: 17
            })
        );
        assert_eq!(
            v[1..8].to_vec(),
            (17..24).map(ViewRow::Row).collect::<Vec<_>>()
        );
        assert_eq!(
            v.last(),
            Some(&ViewRow::Fold {
                first: 24,
                count: 17
            })
        );
        assert_eq!(fold(&rows, true, &BTreeSet::new()).len(), 41);
        // First fold open: rows 0..=23 plus the trailing fold.
        assert_eq!(fold(&rows, false, &BTreeSet::from([0])).len(), 25);
    }

    #[test]
    fn short_runs_are_not_folded() {
        let rows: Vec<AlignedRow> = (0..9)
            .map(|i| AlignedRow {
                left: Some(i),
                right: Some(i),
                kind: if i == 4 {
                    RowKind::Added
                } else {
                    RowKind::Equal
                },
            })
            .collect();
        assert!(
            fold(&rows, false, &BTreeSet::new())
                .iter()
                .all(|r| matches!(r, ViewRow::Row(_)))
        );
    }

    #[test]
    fn ruler_marks_are_fractions() {
        let rows: Vec<AlignedRow> = (0..10)
            .map(|i| AlignedRow {
                left: Some(i),
                right: Some(i),
                kind: if (5..7).contains(&i) {
                    RowKind::Removed
                } else {
                    RowKind::Equal
                },
            })
            .collect();
        assert_eq!(
            ruler_marks(&rows),
            [Mark {
                start: 0.5,
                len: 0.2,
                kind: RowKind::Removed
            }]
        );
    }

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
    fn long_lines_are_indexed_per_side() {
        let long = "x".repeat(LONG_LINE_COLS + 1);
        let tabs = "\t".repeat(2000);
        let d = file_diff(
            &Content::Text(format!("short\n{long}\n")),
            &Content::Text(format!("{tabs}\nshort\n{long}é\n")),
            &DiffOptions::default(),
        );
        let lines = |v: &[LongLine]| v.iter().map(|l| l.line).collect::<Vec<_>>();
        assert_eq!(lines(&d.long_lines.left), [1]);
        // A raw line of 2000 tabs is short, but its display line is not.
        assert_eq!(lines(&d.long_lines.right), [0, 2]);
        let r = d.raw_line_at(1, 2).unwrap();
        assert_eq!(
            (r.len(), r.byte_of(LONG_LINE_COLS + 1)),
            (LONG_LINE_COLS + 2, LONG_LINE_COLS + 1)
        );
        assert!(r.cols.is_some());
        assert_eq!(d.shown_line_at(1, 0).unwrap().len(), 8000);
        assert!(d.raw_line_at(0, 0).unwrap().cols.is_none());
        assert!(d.raw_line_at(0, 9).is_none());
        assert!(
            file_diff(&Content::Binary, &Content::Binary, &DiffOptions::default())
                .long_lines
                .left
                .is_empty()
        );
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
