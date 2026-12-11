//! Line-based diffing for the side-by-side viewer (TortoiseGitMerge).
//!
//! A histogram diff on lines (gix's imara-diff), followed by an alignment
//! pass that pairs removed/added runs into "changed" rows so both panes
//! scroll together.

use crate::textfile::Eol;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffOptions {
    pub whitespace: Whitespace,
    pub ignore_case: bool,
    /// Treat `\r\n` and `\n` line endings as equal.
    pub ignore_eol: bool,
    /// Columns per tab stop of the display lines.
    pub tab_size: usize,
}

impl Default for DiffOptions {
    fn default() -> Self {
        DiffOptions {
            whitespace: Whitespace::default(),
            ignore_case: false,
            ignore_eol: false,
            tab_size: DEFAULT_TAB_SIZE,
        }
    }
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

/// `line` as the options compare it. A trailing line feed (the three-way
/// merge's mark of a last line without a terminator) is kept as it is.
fn normalize(line: &str, o: &DiffOptions) -> String {
    if let Some(body) = line.strip_suffix('\n') {
        let mut s = normalize(body, o);
        s.push('\n');
        return s;
    }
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
    diff_keys(
        a.iter().map(|l| normalize(l, o)),
        b.iter().map(|l| normalize(l, o)),
        a.len(),
    )
}

/// As `diff_lines`, over lines with their terminators. The text is
/// normalized by the whitespace and case options; unless `o.ignore_eol`,
/// the terminator is then compared too (LF, CRLF and none are three
/// terminators). The options never apply to the terminator, so "Ignore all
/// whitespaces" does not hide a CRLF / LF difference.
///
/// The texts hold no `\n`. The terminator is keyed after the text as `\n`
/// for LF, `\n\r` for CRLF and nothing for none: white space only, so the
/// slider heuristics still see blank lines as blank.
pub fn diff_terminated(a: &[(&str, Eol)], b: &[(&str, Eol)], o: &DiffOptions) -> Vec<Edit> {
    let key = |&(l, e): &(&str, Eol)| {
        let mut k = normalize(l, o);
        if !o.ignore_eol {
            k.push_str(match e {
                Eol::Lf => "\n",
                Eol::CrLf => "\n\r",
                Eol::None => "",
            });
        }
        k
    };
    diff_keys(a.iter().map(key), b.iter().map(key), a.len())
}

/// The edit script between two lists of comparison keys; `a_len` is the
/// length of the first.
fn diff_keys(
    a: impl Iterator<Item = String>,
    b: impl Iterator<Item = String>,
    a_len: usize,
) -> Vec<Edit> {
    use gix::diff::blob::{Algorithm, Diff, InternedInput};

    let mut input: InternedInput<String> = InternedInput::default();
    input.update_before(a);
    input.update_after(b);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);

    let mut edits = Vec::with_capacity(a_len);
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
    while i < a_len {
        edits.push(Edit::Equal(i, j));
        i += 1;
        j += 1;
    }
    edits
}

/// Width of a tab stop in the viewers' display columns when no setting
/// says otherwise.
pub const DEFAULT_TAB_SIZE: usize = 4;

/// The columns a tab at display column `col` takes with `tab`-column stops
/// (a `tab` of 0 counts as 1).
pub fn tab_cols(col: usize, tab: usize) -> usize {
    let tab = tab.max(1);
    tab - col % tab
}

/// A line as the viewers show it: no `\r`, tabs expanded to `tab`-column stops.
pub fn display_line(line: &str, tab: usize) -> String {
    let mut out = String::with_capacity(line.len());
    let mut col = 0;
    for c in line.chars() {
        match c {
            '\r' => {}
            '\t' => {
                let n = tab_cols(col, tab);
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

/// A line with every `\r` dropped and tabs kept: the text a copy yields.
/// Every `\r` goes, a stray one in mid-line included, as `display_line`
/// does not show any either: a copy matches what the pane displays.
pub fn raw_line(line: &str) -> String {
    line.chars().filter(|&c| c != '\r').collect()
}

/// The display column where char `ch` of `raw` starts, with `tab`-column
/// stops. `ch` is clamped to the char count; the end gives the line's
/// display width.
pub fn display_col(raw: &str, ch: usize, tab: usize) -> usize {
    raw.chars().take(ch).fold(0, |col, c| {
        col + if c == '\t' { tab_cols(col, tab) } else { 1 }
    })
}

/// The char boundary of `raw` whose display column is nearest to `col`; a tie
/// goes to the earlier boundary. Past the end it gives the char count.
pub fn char_at_col(raw: &str, col: usize, tab: usize) -> usize {
    let mut at = 0;
    let mut ch = 0;
    for c in raw.chars() {
        let next = at + if c == '\t' { tab_cols(at, tab) } else { 1 };
        if next > col {
            return if col - at <= next - col { ch } else { ch + 1 };
        }
        at = next;
        ch += 1;
    }
    ch
}

/// Minimum Dice similarity for two lines to be shown as one changed row.
const PAIR_THRESHOLD: f64 = 0.5;
/// Above this many candidate pairs in one block, pair positionally instead.
const MAX_PAIRING_CELLS: usize = 10_000;

fn bigrams(line: &str) -> Vec<(char, char)> {
    let chars: Vec<char> = line.trim().chars().collect();
    let mut v: Vec<(char, char)> = chars.windows(2).map(|w| (w[0], w[1])).collect();
    v.sort_unstable();
    v
}

/// Dice coefficient over character bigrams (two empty lines score 1.0).
fn similarity(a: &str, b: &str, ba: &[(char, char)], bb: &[(char, char)]) -> f64 {
    let (ta, tb) = (a.trim(), b.trim());
    if ta == tb {
        return 1.0;
    }
    if ba.is_empty() || bb.is_empty() {
        // Too short for bigrams: Dice over single characters instead.
        let mut ca: Vec<char> = ta.chars().collect();
        let mut cb: Vec<char> = tb.chars().collect();
        ca.sort_unstable();
        cb.sort_unstable();
        let (mut i, mut j, mut common) = (0, 0, 0usize);
        while i < ca.len() && j < cb.len() {
            match ca[i].cmp(&cb[j]) {
                std::cmp::Ordering::Equal => {
                    common += 1;
                    i += 1;
                    j += 1;
                }
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
            }
        }
        return 2.0 * common as f64 / (ca.len() + cb.len()) as f64;
    }
    let (mut i, mut j, mut common) = (0, 0, 0usize);
    while i < ba.len() && j < bb.len() {
        match ba[i].cmp(&bb[j]) {
            std::cmp::Ordering::Equal => {
                common += 1;
                i += 1;
                j += 1;
            }
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
        }
    }
    2.0 * common as f64 / (ba.len() + bb.len()) as f64
}

/// Order-preserving pairs `(index into dels, index into ins)` maximizing total
/// similarity; only pairs scoring at least `PAIR_THRESHOLD` count.
fn pair_block(dels: &[usize], ins: &[usize], a: &[&str], b: &[&str]) -> Vec<(usize, usize)> {
    let (n, m) = (dels.len(), ins.len());
    if n == 0 || m == 0 {
        return Vec::new();
    }
    if n * m > MAX_PAIRING_CELLS {
        return (0..n.min(m)).map(|k| (k, k)).collect();
    }
    let ba: Vec<_> = dels.iter().map(|&i| bigrams(a[i])).collect();
    let bb: Vec<_> = ins.iter().map(|&j| bigrams(b[j])).collect();
    let mut dp = vec![vec![0.0f64; m + 1]; n + 1];
    let mut sim = vec![vec![0.0f64; m]; n];
    for i in 0..n {
        for j in 0..m {
            sim[i][j] = similarity(a[dels[i]], b[ins[j]], &ba[i], &bb[j]);
            let mut best = dp[i][j + 1].max(dp[i + 1][j]);
            if sim[i][j] >= PAIR_THRESHOLD {
                best = best.max(dp[i][j] + sim[i][j]);
            }
            dp[i + 1][j + 1] = best;
        }
    }
    let (mut i, mut j) = (n, m);
    let mut pairs = Vec::new();
    while i > 0 && j > 0 {
        if sim[i - 1][j - 1] >= PAIR_THRESHOLD && dp[i][j] == dp[i - 1][j - 1] + sim[i - 1][j - 1] {
            pairs.push((i - 1, j - 1));
            i -= 1;
            j -= 1;
        } else if dp[i][j] == dp[i - 1][j] {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    pairs.reverse();
    pairs
}

/// Aligns an edit script into side-by-side rows: within each block of
/// deletions/insertions, lines are paired as "changed" by similarity (order
/// preserved) and the rest padded. `a` and `b` are the lines the edits index.
pub fn align(edits: &[Edit], a: &[&str], b: &[&str]) -> Vec<AlignedRow> {
    let mut rows = Vec::with_capacity(edits.len());
    let mut dels = Vec::new();
    let mut ins = Vec::new();
    let flush = |rows: &mut Vec<AlignedRow>, dels: &mut Vec<usize>, ins: &mut Vec<usize>| {
        let mut emit = |l: Option<usize>, r: Option<usize>, kind| {
            rows.push(AlignedRow {
                left: l,
                right: r,
                kind,
            });
        };
        let (mut di, mut ii) = (0, 0);
        let pairs = pair_block(dels, ins, a, b);
        for (pd, pi) in pairs.into_iter().chain([(dels.len(), ins.len())]) {
            while di < pd {
                emit(Some(dels[di]), None, RowKind::Removed);
                di += 1;
            }
            while ii < pi {
                emit(None, Some(ins[ii]), RowKind::Added);
                ii += 1;
            }
            if pd < dels.len() {
                emit(Some(dels[pd]), Some(ins[pi]), RowKind::Changed);
                di += 1;
                ii += 1;
            }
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

/// Splits a line into runs of word chars, runs of whitespace and single other
/// chars, as `(char range, text)`.
fn tokens(s: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    #[derive(PartialEq, Clone, Copy)]
    enum Class {
        Word,
        Space,
        Other,
    }
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            Class::Word
        } else if c.is_whitespace() {
            Class::Space
        } else {
            Class::Other
        }
    };
    let mut out = Vec::new();
    let mut start: Option<(usize, usize, Class)> = None; // (char idx, byte idx, class)
    let mut n = 0;
    for (bi, c) in s.char_indices() {
        let cl = class(c);
        match start {
            Some((_, _, sc)) if sc == cl && cl != Class::Other => {}
            _ => {
                if let Some((ci, sb, _)) = start {
                    out.push((ci..n, &s[sb..bi]));
                }
                start = Some((n, bi, cl));
            }
        }
        n += 1;
    }
    if let Some((ci, sb, _)) = start {
        out.push((ci..n, &s[sb..]));
    }
    out
}

fn merge_ranges(mut v: Vec<std::ops::Range<usize>>) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::with_capacity(v.len());
    for r in v.drain(..) {
        match out.last_mut() {
            Some(l) if l.end == r.start => l.end = r.end,
            _ => out.push(r),
        }
    }
    out
}

/// What the changed-character highlight compares (TortoiseGitMerge's
/// "Inline diff word-wise").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InlineMode {
    /// Runs of word chars, runs of white space and single other chars.
    #[default]
    Word,
    /// Every character on its own.
    Char,
}

/// Every char of `s` as its own token, as `(char range, text)`.
fn char_tokens(s: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    s.char_indices()
        .enumerate()
        .map(|(n, (b, c))| (n..n + 1, &s[b..b + c.len_utf8()]))
        .collect()
}

/// The changed character ranges (char indices) of a left/right line pair,
/// compared by words or by characters.
pub fn changed_segments(
    left: &str,
    right: &str,
    mode: InlineMode,
) -> (Vec<std::ops::Range<usize>>, Vec<std::ops::Range<usize>>) {
    use gix::diff::blob::{Algorithm, Diff, InternedInput};

    let split = match mode {
        InlineMode::Word => tokens,
        InlineMode::Char => char_tokens,
    };
    let (lt, rt) = (split(left), split(right));
    let mut input: InternedInput<&str> = InternedInput::default();
    input.update_before(lt.iter().map(|t| t.1));
    input.update_after(rt.iter().map(|t| t.1));
    let diff = Diff::compute(Algorithm::Histogram, &input);
    let (mut l, mut r) = (Vec::new(), Vec::new());
    for h in diff.hunks() {
        if let (Some(f), Some(e)) = (
            lt.get(h.before.start as usize),
            h.before.end.checked_sub(1).and_then(|e| lt.get(e as usize)),
        ) {
            l.push(f.0.start..e.0.end);
        }
        if let (Some(f), Some(e)) = (
            rt.get(h.after.start as usize),
            h.after.end.checked_sub(1).and_then(|e| rt.get(e as usize)),
        ) {
            r.push(f.0.start..e.0.end);
        }
    }
    (merge_ranges(l), merge_ranges(r))
}

/// Changed-character ranges (char indices) of a left/right line pair.
pub type Segments = (Vec<std::ops::Range<usize>>, Vec<std::ops::Range<usize>>);

/// Per-row segments for `Changed` rows (`None` for the others), over display
/// lines, by words or by characters.
pub fn row_segments(
    rows: &[AlignedRow],
    left: &[String],
    right: &[String],
    mode: InlineMode,
) -> Vec<Option<Segments>> {
    rows.iter()
        .map(|r| match (r.kind, r.left, r.right) {
            (RowKind::Changed, Some(l), Some(rr)) => {
                Some(changed_segments(&left[l], &right[rr], mode))
            }
            _ => None,
        })
        .collect()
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

/// Rewrites the header of a `git diff --no-index` patch to the repository's
/// names, as "Create patch file" does when both reflected names are known
/// (`OnEditCreateunifieddifffile`): when the first line starts with
/// `diff --git ` and the second with `index `, the first line becomes
/// `diff --git "a/<base>" "b/<mine>"` and the header's `---` and `+++` lines
/// `--- "a/<base>"` and `+++ "b/<mine>"`. Any other patch is returned as is.
pub fn reflect_headers(patch: &[u8], base: &str, mine: &str) -> Vec<u8> {
    let lines: Vec<&[u8]> = patch.split_inclusive(|b| *b == b'\n').collect();
    let starts = |i: usize, p: &[u8]| lines.get(i).is_some_and(|l| l.starts_with(p));
    if !starts(0, b"diff --git ") || !starts(1, b"index ") {
        return patch.to_vec();
    }
    let eol = |l: &[u8]| -> Vec<u8> {
        let n = l
            .iter()
            .rev()
            .take_while(|b| **b == b'\n' || **b == b'\r')
            .count();
        l[l.len() - n..].to_vec()
    };
    let (mut minus, mut plus) = (false, false);
    let mut out = Vec::with_capacity(patch.len());
    for (i, l) in lines.iter().enumerate() {
        let new = if i == 0 {
            Some(format!("diff --git \"a/{base}\" \"b/{mine}\""))
        } else if l.starts_with(b"@@") {
            // The header ends at the first hunk.
            out.extend(lines[i..].concat());
            break;
        } else if !minus && l.starts_with(b"--- ") {
            minus = true;
            Some(format!("--- \"a/{base}\""))
        } else if !plus && l.starts_with(b"+++ ") {
            plus = true;
            Some(format!("+++ \"b/{mine}\""))
        } else {
            None
        };
        match new {
            Some(text) => {
                out.extend(text.as_bytes());
                out.extend(eol(l));
            }
            None => out.extend(*l),
        }
    }
    out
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

    #[test]
    fn reflect_headers_rewrites_a_no_index_patch() {
        let patch = b"diff --git a/tmp/x/o b/tmp/x/m\nindex 422c2b7..0f7bc76 100644\n--- a/tmp/x/o\n+++ b/tmp/x/m\n@@ -1,2 +1,2 @@\n a\n--- b\n+++ c\n";
        assert_eq!(
            String::from_utf8(reflect_headers(patch, "src/o.rs", "src/m.rs")).unwrap(),
            "diff --git \"a/src/o.rs\" \"b/src/m.rs\"\nindex 422c2b7..0f7bc76 100644\n--- \"a/src/o.rs\"\n+++ \"b/src/m.rs\"\n@@ -1,2 +1,2 @@\n a\n--- b\n+++ c\n"
        );
        // Other output is left as it is.
        for other in [
            &b"--- a\n+++ b\n@@ -1 +1 @@\n-a\n+b\n"[..],
            b"diff --git a/x b/x\nnew file mode 100644\n",
            b"",
        ] {
            assert_eq!(reflect_headers(other, "o", "m"), other);
        }
    }

    #[test]
    fn normalize_keeps_a_trailing_line_feed() {
        for whitespace in [
            Whitespace::Compare,
            Whitespace::IgnoreChanges,
            Whitespace::IgnoreAll,
        ] {
            let o = DiffOptions {
                whitespace,
                ignore_case: true,
                ignore_eol: true,
                ..DiffOptions::default()
            };
            assert!(normalize("A b \n", &o).ends_with('\n'), "{whitespace:?}");
            assert_eq!(
                normalize("A b \n", &o).trim_end_matches('\n'),
                normalize("A b ", &o)
            );
            assert!(!normalize("A b ", &o).ends_with('\n'));
        }
    }

    #[test]
    fn display_columns_follow_tabs_and_chars() {
        // '\t' cols 0..4, 'æ' 4, 'b' 5, '\t' 6..8, 'c' 8, end 9
        let raw = "\tæb\tc";
        assert_eq!(
            (0..=6)
                .map(|ch| display_col(raw, ch, 4))
                .collect::<Vec<_>>(),
            [0, 4, 5, 6, 8, 9, 9]
        );
        assert_eq!(char_at_col(raw, 0, 4), 0);
        assert_eq!(char_at_col(raw, 1, 4), 0);
        assert_eq!(char_at_col(raw, 3, 4), 1);
        assert_eq!(char_at_col(raw, 5, 4), 2);
        assert_eq!(char_at_col(raw, 50, 4), 5);
        assert_eq!(
            display_line(&raw_line("a\tb\r"), 4),
            display_line("a\tb\r", 4)
        );
        // A stray mid-line `\r` goes too, as the pane does not show it.
        assert_eq!(raw_line("a\rb\r"), "ab");
        assert_eq!(display_line("a\rb", 4), "ab");
    }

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
        let rows = align(&edits, &a, &b);
        assert_eq!(
            rows.iter().map(|r| r.kind).collect::<Vec<_>>(),
            [
                RowKind::Equal,
                // "b" and "B" share no bigrams (similarity 0 < 0.5), so they
                // are no longer paired as one changed row.
                RowKind::Removed,
                RowKind::Added,
                RowKind::Equal,
                RowKind::Equal,
                RowKind::Added
            ]
        );
        let blocks = difference_blocks(&rows);
        assert_eq!(blocks, [1, 5]);
        assert_eq!(next_block(&blocks, None), Some(1));
        assert_eq!(next_block(&blocks, Some(1)), Some(5));
        assert_eq!(next_block(&blocks, Some(5)), None);
        assert_eq!(prev_block(&blocks, Some(5)), Some(1));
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
            tab_size: DEFAULT_TAB_SIZE,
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
    fn tab_sizes_two_and_eight() {
        // tab 2: '\t' 0..2, 'a' 2, '\t' 3..4, 'b' 4, end 5
        let raw = "\ta\tb";
        assert_eq!(display_line(raw, 2), "  a b");
        assert_eq!(
            (0..=4)
                .map(|ch| display_col(raw, ch, 2))
                .collect::<Vec<_>>(),
            [0, 2, 3, 4, 5]
        );
        assert_eq!(char_at_col(raw, 1, 2), 0);
        assert_eq!(char_at_col(raw, 3, 2), 2);
        // tab 8: '\t' 0..8, 'a' 8, '\t' 9..16, 'b' 16, end 17
        assert_eq!(display_line(raw, 8), "        a       b");
        assert_eq!(
            (0..=4)
                .map(|ch| display_col(raw, ch, 8))
                .collect::<Vec<_>>(),
            [0, 8, 9, 16, 17]
        );
        assert_eq!(char_at_col(raw, 4, 8), 0);
        assert_eq!(char_at_col(raw, 5, 8), 1);
        assert_eq!(char_at_col(raw, 13, 8), 3);
        assert_eq!(char_at_col(raw, 12, 8), 2);
    }

    #[test]
    fn display_line_expands_tabs_and_drops_cr() {
        assert_eq!(display_line("\tfoo\r", 4), "    foo");
        assert_eq!(display_line("ab\tc", 4), "ab  c");
    }

    #[test]
    fn pairs_by_similarity_not_position() {
        let a = ["fn foo() {", "    let x = 1;"];
        let b = ["    let x = 2;"];
        let rows = align(&diff_lines(&a, &b, &DiffOptions::default()), &a, &b);
        assert_eq!(
            rows.iter()
                .map(|r| (r.left, r.right, r.kind))
                .collect::<Vec<_>>(),
            [
                (Some(0), None, RowKind::Removed),
                (Some(1), Some(0), RowKind::Changed)
            ]
        );
    }

    #[test]
    fn short_lines_pair_by_character_overlap() {
        let kinds = |a: &[&str], b: &[&str]| {
            align(&diff_lines(a, b, &DiffOptions::default()), a, b)
                .iter()
                .map(|r| r.kind)
                .collect::<Vec<_>>()
        };
        assert_eq!(kinds(&["}"], &["};"]), [RowKind::Changed]);
        assert_eq!(kinds(&["x"], &["y"]), [RowKind::Removed, RowKind::Added]);
    }

    #[test]
    fn dissimilar_lines_are_not_paired() {
        let a = ["alpha beta gamma"];
        let b = ["}"];
        let rows = align(&diff_lines(&a, &b, &DiffOptions::default()), &a, &b);
        assert_eq!(
            rows.iter().map(|r| r.kind).collect::<Vec<_>>(),
            [RowKind::Removed, RowKind::Added]
        );
    }

    #[test]
    #[allow(clippy::single_range_in_vec_init)]
    fn segments_use_char_columns() {
        assert_eq!(
            changed_segments("let x = 1;", "let x = 2;", InlineMode::Word),
            (vec![8..9], vec![8..9])
        );
        // multi-byte and expanded tabs: "æøå" are 3 chars, 6 bytes
        assert_eq!(
            changed_segments("    æøå = 1", "    æøå = 22", InlineMode::Word),
            (vec![10..11], vec![10..12])
        );
    }
}

#[cfg(test)]
mod terminated_tests {
    use super::*;

    fn opts(ignore_eol: bool) -> DiffOptions {
        DiffOptions {
            ignore_eol,
            ..DiffOptions::default()
        }
    }

    fn all_equal(e: &[Edit]) -> bool {
        e.iter().all(|e| matches!(e, Edit::Equal(..)))
    }

    #[test]
    fn crlf_against_lf_differs_only_when_endings_are_compared() {
        let a = [("a", Eol::CrLf), ("b", Eol::CrLf)];
        let b = [("a", Eol::Lf), ("b", Eol::CrLf)];
        let compared = diff_terminated(&a, &b, &opts(false));
        assert_eq!(
            compared,
            [Edit::Delete(0), Edit::Insert(0), Edit::Equal(1, 1)]
        );
        assert!(all_equal(&diff_terminated(&a, &b, &opts(true))));
        assert_eq!(diff_terminated(&a, &b, &opts(true)).len(), 2);
    }

    #[test]
    fn a_missing_terminator_is_its_own_ending() {
        let a = [("x", Eol::Lf), ("last", Eol::None)];
        let b = [("x", Eol::Lf), ("last", Eol::Lf)];
        assert!(!all_equal(&diff_terminated(&a, &b, &opts(false))));
        assert!(all_equal(&diff_terminated(&a, &b, &opts(true))));
        let c = [("x", Eol::Lf), ("last", Eol::CrLf)];
        assert!(!all_equal(&diff_terminated(&a, &c, &opts(false))));
    }

    #[test]
    fn whitespace_options_never_hide_an_ending() {
        let a = [("a  b", Eol::CrLf)];
        let b = [("ab", Eol::Lf)];
        let o = DiffOptions {
            whitespace: Whitespace::IgnoreAll,
            ignore_case: true,
            ..opts(false)
        };
        assert!(!all_equal(&diff_terminated(&a, &b, &o)));
        // The text alone is equal under these options.
        let c = [("A B", Eol::Lf)];
        assert!(all_equal(&diff_terminated(&c, &b, &o)));
    }

    #[test]
    fn an_ending_only_change_is_a_changed_row_without_segments() {
        let a = [("same text", Eol::CrLf)];
        let b = [("same text", Eol::Lf)];
        let e = diff_terminated(&a, &b, &opts(false));
        let (ta, tb) = (["same text"], ["same text"]);
        let rows = align(&e, &ta, &tb);
        assert_eq!(
            rows,
            [AlignedRow {
                left: Some(0),
                right: Some(0),
                kind: RowKind::Changed
            }]
        );
        let lines = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            row_segments(&rows, &lines(&ta), &lines(&tb), InlineMode::Word),
            [Some((vec![], vec![]))]
        );
    }
}

#[cfg(test)]
mod inline_mode_tests {
    use super::*;

    #[test]
    #[allow(clippy::single_range_in_vec_init)]
    fn char_mode_marks_single_characters() {
        assert_eq!(
            changed_segments("abc", "abd", InlineMode::Char),
            (vec![2..3], vec![2..3])
        );
        assert_eq!(
            changed_segments("abc", "abd", InlineMode::Word),
            (vec![0..3], vec![0..3])
        );
        assert_eq!(InlineMode::default(), InlineMode::Word);
        // Multi-byte chars count as one.
        assert_eq!(
            changed_segments("æøå x", "æøa x", InlineMode::Char),
            (vec![2..3], vec![2..3])
        );
    }
}
