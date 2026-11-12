//! Line-based diffing for the side-by-side viewer (TortoiseGitMerge).
//!
//! A histogram diff on lines (gix's imara-diff), followed by an alignment
//! pass that pairs removed/added runs into "changed" rows so both panes
//! scroll together.

/// Whitespace handling (TortoiseGitMerge's "Ignore whitespace" options).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Whitespace {
    /// Compare lines exactly.
    #[default]
    Compare,
    /// Ignore changes in the amount of whitespace (like `git diff -b`).
    IgnoreChanges,
    /// Ignore all whitespace (like `git diff -w`).
    IgnoreAll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiffOptions {
    pub whitespace: Whitespace,
    pub ignore_case: bool,
    /// Treat `\r\n` and `\n` line endings as equal.
    pub ignore_eol: bool,
}

/// One step of an edit script: indices into the left (`a`) and right (`b`) lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    Equal(usize, usize),
    Delete(usize),
    Insert(usize),
}

/// How a row of the aligned view differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Equal,
    /// Only on the left.
    Removed,
    /// Only on the right.
    Added,
    /// Present on both sides with different content.
    Changed,
}

/// A row of the side-by-side view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlignedRow {
    pub left: Option<usize>,
    pub right: Option<usize>,
    pub kind: RowKind,
}

/// Splits text into lines, keeping no terminators; a trailing newline does not
/// produce an extra empty line.
pub fn split_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

fn normalize(line: &str, o: &DiffOptions) -> String {
    let line = if o.ignore_eol {
        line.trim_end_matches('\r')
    } else {
        line
    };
    let mut s: String = match o.whitespace {
        Whitespace::Compare => line.to_owned(),
        Whitespace::IgnoreAll => line.chars().filter(|c| !c.is_whitespace()).collect(),
        Whitespace::IgnoreChanges => {
            let mut out = String::with_capacity(line.len());
            let mut in_ws = false;
            for c in line.trim_end().chars() {
                if c.is_whitespace() {
                    if !in_ws {
                        out.push(' ');
                    }
                    in_ws = true;
                } else {
                    out.push(c);
                    in_ws = false;
                }
            }
            out
        }
    };
    if o.ignore_case {
        s = s.to_lowercase();
    }
    s
}

/// Computes an edit script turning `a` into `b` (histogram diff, with git's
/// slider post-processing so hunks sit where a reader expects them).
pub fn diff_lines(a: &[&str], b: &[&str], o: &DiffOptions) -> Vec<Edit> {
    use gix::diff::blob::{Algorithm, Diff, InternedInput};

    let mut input: InternedInput<String> = InternedInput::default();
    input.update_before(a.iter().map(|l| normalize(l, o)));
    input.update_after(b.iter().map(|l| normalize(l, o)));
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);

    let mut edits = Vec::with_capacity(a.len().max(b.len()));
    let (mut i, mut j) = (0usize, 0usize);
    for h in diff.hunks() {
        let (bs, be) = (h.before.start as usize, h.before.end as usize);
        let (as_, ae) = (h.after.start as usize, h.after.end as usize);
        while i < bs {
            edits.push(Edit::Equal(i, j));
            i += 1;
            j += 1;
        }
        edits.extend((bs..be).map(Edit::Delete));
        edits.extend((as_..ae).map(Edit::Insert));
        (i, j) = (be, ae);
    }
    while i < a.len() {
        edits.push(Edit::Equal(i, j));
        i += 1;
        j += 1;
    }
    edits
}

/// A line as the viewers show it: no `\r`, tabs expanded to 4-column stops.
pub fn display_line(line: &str) -> String {
    const TAB: usize = 4;
    let mut out = String::with_capacity(line.len());
    let mut col = 0;
    for c in line.chars() {
        match c {
            '\r' => {}
            '\t' => {
                let n = TAB - col % TAB;
                out.extend(std::iter::repeat_n(' ', n));
                col += n;
            }
            c => {
                out.push(c);
                col += 1;
            }
        }
    }
    out
}

/// Aligns an edit script into side-by-side rows: within each block of
/// deletions/insertions, lines are paired as "changed" and the rest padded.
pub fn align(edits: &[Edit]) -> Vec<AlignedRow> {
    let mut rows = Vec::with_capacity(edits.len());
    let mut dels = Vec::new();
    let mut ins = Vec::new();
    let flush = |rows: &mut Vec<AlignedRow>, dels: &mut Vec<usize>, ins: &mut Vec<usize>| {
        let n = dels.len().max(ins.len());
        for k in 0..n {
            let (l, r) = (dels.get(k).copied(), ins.get(k).copied());
            let kind = match (l, r) {
                (Some(_), Some(_)) => RowKind::Changed,
                (Some(_), None) => RowKind::Removed,
                _ => RowKind::Added,
            };
            rows.push(AlignedRow {
                left: l,
                right: r,
                kind,
            });
        }
        dels.clear();
        ins.clear();
    };
    for e in edits {
        match *e {
            Edit::Equal(i, j) => {
                flush(&mut rows, &mut dels, &mut ins);
                rows.push(AlignedRow {
                    left: Some(i),
                    right: Some(j),
                    kind: RowKind::Equal,
                });
            }
            Edit::Delete(i) => dels.push(i),
            Edit::Insert(j) => ins.push(j),
        }
    }
    flush(&mut rows, &mut dels, &mut ins);
    rows
}

/// Start row of every block of differences (for next/previous difference).
pub fn difference_blocks(rows: &[AlignedRow]) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut prev_equal = true;
    for (i, r) in rows.iter().enumerate() {
        let eq = r.kind == RowKind::Equal;
        if !eq && prev_equal {
            starts.push(i);
        }
        prev_equal = eq;
    }
    starts
}

/// The next block start after `current` (`None` at the end).
pub fn next_block(blocks: &[usize], current: Option<usize>) -> Option<usize> {
    match current {
        None => blocks.first().copied(),
        Some(c) => blocks.iter().copied().find(|&b| b > c),
    }
}

/// The previous block start before `current`.
pub fn prev_block(blocks: &[usize], current: Option<usize>) -> Option<usize> {
    let c = current?;
    blocks.iter().copied().rev().find(|&b| b < c)
}

/// Renders an edit script as a unified diff with `context` lines.
pub fn unified(
    a: &[&str],
    b: &[&str],
    edits: &[Edit],
    name_a: &str,
    name_b: &str,
    context: usize,
) -> String {
    let mut out = format!("--- {name_a}\n+++ {name_b}\n");
    let n = edits.len();
    let changed: Vec<usize> = (0..n)
        .filter(|&i| !matches!(edits[i], Edit::Equal(..)))
        .collect();
    if changed.is_empty() {
        return out;
    }
    let mut groups: Vec<(usize, usize)> = Vec::new();
    for &c in &changed {
        let start = c.saturating_sub(context);
        let end = (c + context + 1).min(n);
        match groups.last_mut() {
            Some(g) if start <= g.1 => g.1 = end,
            _ => groups.push((start, end)),
        }
    }
    for (start, end) in groups {
        let (mut a0, mut b0) = (None, None);
        let (mut ac, mut bc) = (0, 0);
        let mut body = String::new();
        for e in &edits[start..end] {
            match *e {
                Edit::Equal(i, j) => {
                    a0.get_or_insert(i);
                    b0.get_or_insert(j);
                    ac += 1;
                    bc += 1;
                    body.push_str(&format!(" {}\n", a[i]));
                }
                Edit::Delete(i) => {
                    a0.get_or_insert(i);
                    ac += 1;
                    body.push_str(&format!("-{}\n", a[i]));
                }
                Edit::Insert(j) => {
                    b0.get_or_insert(j);
                    bc += 1;
                    body.push_str(&format!("+{}\n", b[j]));
                }
            }
        }
        let a_start = a0.map_or(0, |v| v + 1);
        let b_start = b0.map_or(0, |v| v + 1);
        out.push_str(&format!("@@ -{a_start},{ac} +{b_start},{bc} @@\n{body}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(a: &[&str], b: &[&str], edits: &[Edit]) -> Vec<String> {
        let mut out = Vec::new();
        let (mut ia, mut ib) = (0, 0);
        for e in edits {
            match *e {
                Edit::Equal(i, j) => {
                    assert_eq!((i, j), (ia, ib));
                    out.push(a[i].to_owned());
                    ia += 1;
                    ib += 1;
                }
                Edit::Delete(i) => {
                    assert_eq!(i, ia);
                    ia += 1;
                }
                Edit::Insert(j) => {
                    assert_eq!(j, ib);
                    out.push(b[j].to_owned());
                    ib += 1;
                }
            }
        }
        assert_eq!((ia, ib), (a.len(), b.len()));
        out
    }

    #[test]
    fn edit_script_reconstructs_target() {
        let cases: [(&str, &str); 5] = [
            ("a\nb\nc\n", "a\nx\nc\n"),
            ("", "one\ntwo\n"),
            ("one\ntwo\n", ""),
            ("a\nb\nc\nd\ne\n", "b\nc\nX\ne\nf\n"),
            ("same\n", "same\n"),
        ];
        for (x, y) in cases {
            let (a, b) = (split_lines(x), split_lines(y));
            let edits = diff_lines(&a, &b, &DiffOptions::default());
            assert_eq!(apply(&a, &b, &edits), b, "{x:?} -> {y:?}");
        }
    }

    #[test]
    fn minimal_and_aligned() {
        let a = split_lines("a\nb\nc\nd\n");
        let b = split_lines("a\nB\nc\nd\ne\n");
        let edits = diff_lines(&a, &b, &DiffOptions::default());
        let changes = edits
            .iter()
            .filter(|e| !matches!(e, Edit::Equal(..)))
            .count();
        assert_eq!(changes, 3);
        let rows = align(&edits);
        assert_eq!(
            rows.iter().map(|r| r.kind).collect::<Vec<_>>(),
            [
                RowKind::Equal,
                RowKind::Changed,
                RowKind::Equal,
                RowKind::Equal,
                RowKind::Added
            ]
        );
        let blocks = difference_blocks(&rows);
        assert_eq!(blocks, [1, 4]);
        assert_eq!(next_block(&blocks, None), Some(1));
        assert_eq!(next_block(&blocks, Some(1)), Some(4));
        assert_eq!(next_block(&blocks, Some(4)), None);
        assert_eq!(prev_block(&blocks, Some(4)), Some(1));
    }

    #[test]
    fn whitespace_options() {
        let a = split_lines("int  x = 1;\nfoo\n");
        let b = split_lines("int x = 1;   \nFOO\n");
        let strict = diff_lines(&a, &b, &DiffOptions::default());
        assert!(strict.iter().any(|e| !matches!(e, Edit::Equal(..))));
        let loose = DiffOptions {
            whitespace: Whitespace::IgnoreChanges,
            ignore_case: true,
            ignore_eol: true,
        };
        assert!(
            diff_lines(&a, &b, &loose)
                .iter()
                .all(|e| matches!(e, Edit::Equal(..)))
        );
    }

    #[test]
    fn unified_output() {
        let a = split_lines("1\n2\n3\n");
        let b = split_lines("1\n2x\n3\n");
        let e = diff_lines(&a, &b, &DiffOptions::default());
        assert_eq!(
            unified(&a, &b, &e, "a/f", "b/f", 3),
            "--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@\n 1\n-2\n+2x\n 3\n"
        );
    }

    #[test]
    fn large_rewrites_stay_fast_and_small() {
        let a: Vec<String> = (0..20_000).map(|i| format!("line {i}")).collect();
        let b: Vec<String> = (0..20_000).map(|i| format!("LINE {i}")).collect();
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        let b: Vec<&str> = b.iter().map(String::as_str).collect();
        let t = std::time::Instant::now();
        let e = diff_lines(&a, &b, &DiffOptions::default());
        assert_eq!(
            e.iter().filter(|e| matches!(e, Edit::Delete(_))).count(),
            20_000
        );
        assert_eq!(apply(&a, &b, &e), b);
        assert!(
            t.elapsed() < std::time::Duration::from_millis(500),
            "{:?}",
            t.elapsed()
        );
    }

    #[test]
    fn display_line_expands_tabs_and_drops_cr() {
        assert_eq!(display_line("\tfoo\r"), "    foo");
        assert_eq!(display_line("ab\tc"), "ab  c");
    }
}
