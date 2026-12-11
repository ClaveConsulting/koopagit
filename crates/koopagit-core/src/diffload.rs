//! What the built-in diff pane shows for one file: aligned display lines and
//! difference blocks, or a one-line placeholder.

use std::collections::BTreeSet;

pub use crate::compare::Content;
use crate::compare::MAX_DIFF_LINES;
use crate::diff::{
    AlignedRow, DEFAULT_TAB_SIZE, DiffOptions, InlineMode, RowKind, Segments, align, diff_lines,
    difference_blocks, display_line, raw_line, row_segments, split_lines,
};
use crate::linecols::{LONG_LINE_COLS, Line, LineCols};
use crate::textfile::Eol;

pub const BINARY_TEXT: &str = "Binary files differ. Press Enter to open them in KoopaGitMerge.";
pub const TOO_LARGE_TEXT: &str = "This file is too large for the built-in diff (over 1 MB or 20,000 lines). Press Enter to open it in KoopaGitMerge.";
pub const SUBMODULE_TEXT: &str = "Submodule entry. Press Enter to open it.";

/// One file's side-by-side diff, ready for the pane.
#[derive(Debug, Clone)]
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
    /// The tab size the display lines were expanded with; the caret and the
    /// selection count raw columns with it.
    pub tab_size: usize,
    /// The terminator of every line of each side, as loaded; empty when the
    /// diff was built from lines without them.
    pub eol_left: Vec<Eol>,
    pub eol_right: Vec<Eol>,
}

impl Default for FileDiff {
    fn default() -> Self {
        FileDiff {
            left: Vec::new(),
            right: Vec::new(),
            raw_left: Vec::new(),
            raw_right: Vec::new(),
            rows: Vec::new(),
            segments: Vec::new(),
            blocks: Vec::new(),
            placeholder: None,
            long_lines: LongLines::default(),
            tab_size: DEFAULT_TAB_SIZE,
            eol_left: Vec::new(),
            eol_right: Vec::new(),
        }
    }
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
    /// one per line), with `tab`-column stops.
    pub fn build(
        raw_left: &[String],
        raw_right: &[String],
        left: &[String],
        right: &[String],
        tab: usize,
    ) -> Self {
        let side = |raw: &[String], shown: &[String]| -> Vec<LongLine> {
            raw.iter()
                .zip(shown)
                .enumerate()
                .filter(|(_, (r, d))| r.len() > LONG_LINE_COLS || d.len() > LONG_LINE_COLS)
                .map(|(line, (r, d))| LongLine {
                    line,
                    raw: LineCols::new(r, tab),
                    display: LineCols::new(d, tab),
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
    /// Computes `segments` again from the rows and the display lines, by
    /// words or by characters, without diffing again.
    pub fn resegment(&mut self, mode: InlineMode) {
        self.segments = row_segments(&self.rows, &self.left, &self.right, mode);
    }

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
            tab: self.tab_size,
        })
    }

    /// The display line `idx` of side `side`, with its index.
    pub fn shown_line_at(&self, side: usize, idx: usize) -> Option<Line<'_>> {
        let lines = if side == 0 { &self.left } else { &self.right };
        Some(Line {
            text: lines.get(idx)?,
            cols: self.long_lines.get(side, idx).map(|l| &l.display),
            tab: self.tab_size,
        })
    }
}

fn placeholder(text: &'static str) -> FileDiff {
    FileDiff {
        placeholder: Some(text),
        ..FileDiff::default()
    }
}

/// The terminator of each line of `split_lines(text)`: a line ending in
/// `\r` before its `\n` is CRLF, and a last line without `\n` has none.
fn eols(text: &str, lines: &[&str]) -> Vec<Eol> {
    let n = lines.len();
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            if i + 1 == n && !text.ends_with('\n') {
                Eol::None
            } else if l.ends_with('\r') {
                Eol::CrLf
            } else {
                Eol::Lf
            }
        })
        .collect()
}

/// Diffs two sides of one file. Line endings are always ignored, but each
/// line's terminator is recorded.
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
    let tab = opts.tab_size;
    let left: Vec<String> = a.iter().map(|l| display_line(l, tab)).collect();
    let right: Vec<String> = b.iter().map(|l| display_line(l, tab)).collect();
    let raw_left: Vec<String> = a.iter().map(|l| raw_line(l)).collect();
    let raw_right: Vec<String> = b.iter().map(|l| raw_line(l)).collect();
    FileDiff {
        segments: row_segments(&rows, &left, &right, InlineMode::Word),
        long_lines: LongLines::build(&raw_left, &raw_right, &left, &right, tab),
        tab_size: tab,
        raw_left,
        raw_right,
        left,
        right,
        blocks: difference_blocks(&rows),
        rows,
        placeholder: None,
        eol_left: eols(&a_text, &a),
        eol_right: eols(&b_text, &b),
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

/// Equal parts of the file the ruler groups rows into: at most this many marks.
pub const MARK_BUCKETS: usize = 400;

/// The ruler's marks: row `i` of `n` falls in bucket `i * MARK_BUCKETS / n`;
/// a bucket with only removed rows is removed, only added rows added, other
/// differences changed. Each run of adjacent same-kind buckets is one mark,
/// from its first difference row to after its last; a bucket of unchanged
/// rows ends a run. A file of up to `MARK_BUCKETS` rows gets one mark per run
/// of same-kind rows.
pub fn ruler_marks(rows: &[AlignedRow]) -> Vec<Mark> {
    let n = rows.len();
    let mut out = Vec::new();
    // The open run: kind, first difference row, end after the last one.
    let mut run: Option<(RowKind, usize, usize)> = None;
    let close = |run: &mut Option<(RowKind, usize, usize)>, out: &mut Vec<Mark>| {
        if let Some((kind, start, end)) = run.take() {
            out.push(Mark {
                start: start as f32 / n as f32,
                len: (end - start) as f32 / n as f32,
                kind,
            });
        }
    };
    let mut i = 0;
    while i < n {
        let bucket = i * MARK_BUCKETS / n;
        let mut kind: Option<RowKind> = None;
        let mut span: Option<(usize, usize)> = None;
        while i < n && i * MARK_BUCKETS / n == bucket {
            let k = rows[i].kind;
            if k != RowKind::Equal {
                kind = Some(match kind {
                    None => k,
                    Some(prev) if prev == k => k,
                    Some(_) => RowKind::Changed,
                });
                span = Some((span.map_or(i, |s| s.0), i + 1));
            }
            i += 1;
        }
        match (kind, span) {
            (Some(k), Some((first, end))) => match &mut run {
                Some((rk, _, rend)) if *rk == k => *rend = end,
                _ => {
                    close(&mut run, &mut out);
                    run = Some((k, first, end));
                }
            },
            _ => close(&mut run, &mut out),
        }
    }
    close(&mut run, &mut out);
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
    fn tab_size_eight_expands_tabs_to_eight_columns() {
        let o = DiffOptions {
            tab_size: 8,
            ..DiffOptions::default()
        };
        let d = file_diff(
            &Content::Text("\ta\n".into()),
            &Content::Text("x\tb\n".into()),
            &o,
        );
        assert_eq!(d.tab_size, 8);
        assert_eq!(d.left, ["        a"]);
        assert_eq!(d.right, ["x       b"]);
        assert_eq!(d.raw_line_at(1, 0).unwrap().display_col(2), 8);
        assert_eq!(FileDiff::default().tab_size, 4);
    }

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

    fn rows_of(kinds: impl IntoIterator<Item = RowKind>) -> Vec<AlignedRow> {
        kinds
            .into_iter()
            .enumerate()
            .map(|(i, kind)| AlignedRow {
                left: Some(i),
                right: Some(i),
                kind,
            })
            .collect()
    }

    /// Today's marks: one per run of same-kind difference rows.
    fn run_marks(rows: &[AlignedRow]) -> Vec<Mark> {
        let n = rows.len() as f32;
        let mut out = Vec::new();
        let mut i = 0;
        while i < rows.len() {
            let (kind, start) = (rows[i].kind, i);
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

    #[test]
    fn ruler_marks_are_bucketed() {
        use RowKind::*;
        // Up to 400 rows: one mark per run, as before.
        let kinds = [Equal, Removed, Removed, Added, Changed, Equal, Added];
        for n in [7usize, 120, 299, 400] {
            let rows = rows_of((0..n).map(|i| kinds[i * 31 % 7]));
            assert_eq!(ruler_marks(&rows), run_marks(&rows), "{n} rows");
        }
        // 100,000 rows, a change on every 7th: at most 400 marks, each
        // starting on a difference row and ending after one.
        let n = 100_000;
        let kind = |i: usize| match i {
            _ if !i.is_multiple_of(7) => Equal,
            _ if i < 30_100 => Removed,
            _ if i < 60_100 => Added,
            _ => Changed,
        };
        // A bucket holding removed and added rows is changed.
        let rows = rows_of((0..n).map(kind));
        let marks = ruler_marks(&rows);
        assert!(marks.len() <= MARK_BUCKETS, "{} marks", marks.len());
        assert_eq!(
            marks.iter().map(|m| m.kind).collect::<Vec<_>>(),
            [Removed, Changed, Added, Changed]
        );
        for m in &marks {
            let first = (m.start * n as f32).round() as usize;
            let last = ((m.start + m.len) * n as f32).round() as usize - 1;
            assert_ne!(rows[first].kind, Equal, "{m:?}");
            assert_ne!(rows[last].kind, Equal, "{m:?}");
        }
        // A bucket of unchanged rows ends a run.
        let mut kinds = vec![Equal; 4000];
        kinds[5] = Added;
        kinds[3000] = Added;
        assert_eq!(ruler_marks(&rows_of(kinds)).len(), 2);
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

#[cfg(test)]
mod eol_tests {
    use super::*;

    #[test]
    fn file_diff_records_each_line_ending() {
        let d = file_diff(
            &Content::Text("a\r\nb\nc".into()),
            &Content::Text("a\nb\r\n".into()),
            &DiffOptions::default(),
        );
        assert_eq!(d.eol_left, [Eol::CrLf, Eol::Lf, Eol::None]);
        assert_eq!(d.eol_right, [Eol::Lf, Eol::CrLf]);
        // A lone CR at the end of the last line is content, not an ending.
        let d = file_diff(
            &Content::Text("x\r".into()),
            &Content::Missing,
            &DiffOptions::default(),
        );
        assert_eq!(d.eol_left, [Eol::None]);
        assert!(d.eol_right.is_empty());
        assert!(FileDiff::default().eol_left.is_empty());
    }
}

#[cfg(test)]
mod resegment_tests {
    use super::*;

    #[test]
    #[allow(clippy::single_range_in_vec_init)]
    fn resegment_switches_modes_without_changing_rows() {
        let mut d = file_diff(
            &Content::Text("same\nlet abc = 1;\n".into()),
            &Content::Text("same\nlet abd = 1;\n".into()),
            &DiffOptions::default(),
        );
        let rows = d.rows.clone();
        assert_eq!(d.segments[1], Some((vec![4..7], vec![4..7])));
        d.resegment(InlineMode::Char);
        assert_eq!(d.rows, rows);
        assert_eq!(d.segments[0], None);
        assert_eq!(d.segments[1], Some((vec![6..7], vec![6..7])));
        d.resegment(InlineMode::Word);
        assert_eq!(d.segments[1], Some((vec![4..7], vec![4..7])));
        // A placeholder has nothing to segment.
        let mut p = file_diff(&Content::Binary, &Content::Binary, &DiffOptions::default());
        p.resegment(InlineMode::Char);
        assert!(p.segments.is_empty());
    }
}
