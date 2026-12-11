//! Editable two-pane document for TortoiseGitMerge's block commands
//! ("Use this text block", "Use both text blocks", "Mark this block", ...).
//!
//! The left pane is the base/original, the right pane is the modified file
//! ("mine"), which is the default target of every "use" command. A *hunk* is
//! one contiguous block of differences, as in the viewer.
//!
//! Each side is a [`TextFile`]: block commands move whole lines with their
//! bytes, so a save writes untouched lines back exactly as they were loaded.

use std::collections::BTreeSet;

use crate::diff::{self, AlignedRow, DiffOptions, Edit, RowKind};
use crate::textfile::{Eol, Line, SaveError, TextFile};

/// The notice when the shown diff has no difference but the files do not
/// match (`IDS_TEXTIDENTICAL_*`): one line for whitespace changes (the lines
/// differ when whitespace is compared, with the same case option), one for
/// the encodings (`TextFile::encoding_name`, a BOM counts) and one for the
/// usual line endings. `None` when nothing differs.
pub fn identical_note(left: &TextFile, right: &TextFile, o: &DiffOptions) -> Option<String> {
    let mut found = Vec::new();
    let strict = DiffOptions {
        whitespace: diff::Whitespace::Compare,
        ..*o
    };
    let (a, b) = (left.texts(), right.texts());
    if diff::diff_lines(&a, &b, &strict)
        .iter()
        .any(|e| !matches!(e, Edit::Equal(..)))
    {
        found.push("Whitespace changes (tabs, spaces)".to_owned());
    }
    let (le, re) = (left.encoding_name(), right.encoding_name());
    if le != re {
        found.push(format!("Encoding ({le}, {re})"));
    }
    if left.usual_eol != right.usual_eol {
        found.push("Newlines".to_owned());
    }
    if found.is_empty() {
        return None;
    }
    let mut text =
        "The text is identical, but the files do not match!\nThe following differences were found:"
            .to_owned();
    for f in found {
        text.push('\n');
        text.push_str(&f);
    }
    Some(text)
}

/// Files over this size (20 MB) load only after the user confirms.
pub const LARGE_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// Files of this size (2 GiB) or more are refused, as in TortoiseGitMerge.
pub const MAX_FILE_BYTES: u64 = i32::MAX as u64;

/// What KoopaGitMerge does with a file, decided before it is loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileCheck {
    Text,
    /// Not a text file: it is not loaded.
    Binary,
    /// Over [`LARGE_FILE_BYTES`]: loaded only after the user confirms.
    Large,
    /// [`MAX_FILE_BYTES`] or more: refused.
    TooBig,
}

/// Classifies a file of `len` bytes whose first bytes (up to 8000) are
/// `head`. A file that starts with a UTF-16 or UTF-32 byte order mark is not
/// binary, though it holds NUL bytes.
pub fn check_file(len: u64, head: &[u8]) -> FileCheck {
    let unicode = [&b"\xFF\xFE"[..], b"\xFE\xFF", b"\x00\x00\xFE\xFF"]
        .iter()
        .any(|bom| head.starts_with(bom));
    if len >= MAX_FILE_BYTES {
        FileCheck::TooBig
    } else if !unicode && crate::compare::is_binary(head) {
        FileCheck::Binary
    } else if len > LARGE_FILE_BYTES {
        FileCheck::Large
    } else {
        FileCheck::Text
    }
}

/// A block of differences: `left[l..l+ll]` versus `right[r..r+rl]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hunk {
    pub left: usize,
    pub left_len: usize,
    pub right: usize,
    pub right_len: usize,
}

/// A block command (spec-menus.md §8.3/§8.4, two-pane variants).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockOp {
    /// Right block := left block ("Use this text block" on the left,
    /// "Use other text block" on the right).
    UseLeftBlock,
    /// Right block := left block + right block.
    UseBothLeftFirst,
    /// Right block := right block + left block.
    UseBothRightFirst,
    /// Left block := right block + left block ("Prepend right block").
    PrependRightToLeft,
    /// Left block := right block ("Use right block" / "Use this block on left").
    ReplaceLeftByRight,
    /// Left block := left block + right block ("Append right block").
    AppendRightToLeft,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiffDoc {
    pub left: TextFile,
    pub right: TextFile,
    /// Marked right-pane lines ("Mark this block").
    pub marks: BTreeSet<usize>,
    pub left_modified: bool,
    pub right_modified: bool,
}

/// Which side a block command writes to.
#[derive(Clone, Copy)]
enum Side {
    Left,
    Right,
}

impl DiffDoc {
    /// An empty side takes the other side's final-newline state.
    pub fn new(mut left: TextFile, mut right: TextFile) -> Self {
        let (lf, rf) = (left.final_newline, right.final_newline);
        if left.lines.is_empty() {
            left.final_newline = rf;
        }
        if right.lines.is_empty() {
            right.final_newline = lf;
        }
        DiffDoc {
            left,
            right,
            ..Default::default()
        }
    }

    pub fn from_bytes(left: &[u8], right: &[u8]) -> Self {
        Self::new(TextFile::load(left), TextFile::load(right))
    }

    /// The decoded left lines, for diff and display.
    pub fn left_texts(&self) -> Vec<&str> {
        self.left.texts()
    }

    pub fn right_texts(&self) -> Vec<&str> {
        self.right.texts()
    }

    /// The hunks for the current text (by a diff of its own; the window
    /// takes them from the shown diff with [`hunks_of_rows`]).
    pub fn hunks(&self, opts: &DiffOptions) -> Vec<Hunk> {
        let a = self.left_texts();
        let b = self.right_texts();
        hunks_of(&diff::diff_lines(&a, &b, opts), a.len(), b.len())
    }

    pub fn apply(&mut self, hunk: Hunk, op: BlockOp) {
        let l = &self.left.lines[hunk.left..hunk.left + hunk.left_len];
        let r = &self.right.lines[hunk.right..hunk.right + hunk.right_len];
        // Lines moved to the other side take that side's line ending.
        let (l_to_right, r_to_left) = (self.copied(l, Side::Right), self.copied(r, Side::Left));
        let (l, r) = (l.to_vec(), r.to_vec());
        match op {
            BlockOp::UseLeftBlock => self.replace_right(hunk, l_to_right),
            BlockOp::UseBothLeftFirst => self.replace_right(hunk, [l_to_right, r].concat()),
            BlockOp::UseBothRightFirst => self.replace_right(hunk, [r, l_to_right].concat()),
            BlockOp::PrependRightToLeft => self.replace_left(hunk, [r_to_left, l].concat()),
            BlockOp::ReplaceLeftByRight => self.replace_left(hunk, r_to_left),
            BlockOp::AppendRightToLeft => self.replace_left(hunk, [l, r_to_left].concat()),
        }
    }

    /// "Use this whole file" from the left: right := left.
    pub fn use_left_file(&mut self) {
        self.right.lines = self.copied(&self.left.lines, Side::Right);
        self.fix_endings(Side::Right);
        self.marks.clear();
        self.right_modified = true;
    }

    /// "Use whole other file" from the right onto the left: left := right.
    pub fn use_right_file(&mut self) {
        self.left.lines = self.copied(&self.right.lines, Side::Left);
        self.fix_endings(Side::Left);
        self.left_modified = true;
    }

    /// Marks or unmarks the right lines of a hunk.
    pub fn mark(&mut self, hunk: Hunk, on: bool) {
        for i in hunk.right..hunk.right + hunk.right_len {
            if on {
                self.marks.insert(i);
            } else {
                self.marks.remove(&i);
            }
        }
    }

    pub fn is_marked(&self, hunk: Hunk) -> bool {
        hunk.right_len > 0
            && (hunk.right..hunk.right + hunk.right_len).all(|i| self.marks.contains(&i))
    }

    /// "Leave only marked blocks": every hunk without marks is reverted to
    /// the left text. `hunks` are the shown diff's, for the current text.
    pub fn leave_only_marked(&mut self, hunks: &[Hunk]) {
        // Work from the bottom up so earlier hunk positions stay valid.
        for &h in hunks.iter().rev() {
            let marked = (h.right..h.right + h.right_len).any(|i| self.marks.contains(&i));
            if !marked {
                self.apply(h, BlockOp::UseLeftBlock);
            }
        }
    }

    /// The right file's bytes for saving, or why it cannot be saved.
    pub fn right_bytes(&self) -> Result<Vec<u8>, SaveError> {
        self.right.to_bytes()
    }

    pub fn left_bytes(&self) -> Result<Vec<u8>, SaveError> {
        self.left.to_bytes()
    }

    fn file(&self, side: Side) -> (&TextFile, &TextFile) {
        match side {
            Side::Left => (&self.left, &self.right),
            Side::Right => (&self.right, &self.left),
        }
    }

    /// The line ending of lines that land on `side`: its usual one, else the
    /// other side's, else LF (`UseViewBlock` in TortoiseGitMerge).
    fn eol_for(&self, side: Side) -> Eol {
        let (dst, src) = self.file(side);
        dst.usual_eol.or(src.usual_eol).unwrap_or(Eol::Lf)
    }

    fn copied(&self, lines: &[Line], to: Side) -> Vec<Line> {
        let eol = self.eol_for(to);
        lines.iter().map(|l| Line { eol, ..l.clone() }).collect()
    }

    /// Every line but the last ends with a terminator; the last has one only
    /// when the file ended with one as loaded.
    fn fix_endings(&mut self, side: Side) {
        let eol = self.eol_for(side);
        let file = match side {
            Side::Left => &mut self.left,
            Side::Right => &mut self.right,
        };
        let final_newline = file.final_newline;
        let n = file.lines.len();
        for (i, l) in file.lines.iter_mut().enumerate() {
            if i + 1 == n && !final_newline {
                l.eol = Eol::None;
            } else if l.eol == Eol::None {
                l.eol = eol;
            }
        }
    }

    fn replace_right(&mut self, h: Hunk, new: Vec<Line>) {
        let n = new.len();
        self.right.lines.splice(h.right..h.right + h.right_len, new);
        self.fix_endings(Side::Right);
        // Drop marks in the replaced range and shift the ones below it.
        let end = h.right + h.right_len;
        self.marks = self
            .marks
            .iter()
            .filter(|&&m| m < h.right || m >= end)
            .map(|&m| if m >= end { m + n - h.right_len } else { m })
            .collect();
        self.right_modified = true;
    }

    fn replace_left(&mut self, h: Hunk, new: Vec<Line>) {
        self.left.lines.splice(h.left..h.left + h.left_len, new);
        self.fix_endings(Side::Left);
        self.left_modified = true;
    }
}

/// Groups an edit script into hunks.
pub fn hunks_of(edits: &[Edit], left_len: usize, right_len: usize) -> Vec<Hunk> {
    let mut out = Vec::new();
    let (mut li, mut ri) = (0usize, 0usize);
    let mut cur: Option<Hunk> = None;
    for e in edits {
        match *e {
            Edit::Equal(i, j) => {
                if let Some(h) = cur.take() {
                    out.push(h);
                }
                li = i + 1;
                ri = j + 1;
            }
            Edit::Delete(i) => {
                let h = cur.get_or_insert(Hunk {
                    left: i,
                    left_len: 0,
                    right: ri,
                    right_len: 0,
                });
                h.left_len += 1;
                li = i + 1;
            }
            Edit::Insert(j) => {
                let h = cur.get_or_insert(Hunk {
                    left: li,
                    left_len: 0,
                    right: j,
                    right_len: 0,
                });
                h.right_len += 1;
                ri = j + 1;
            }
        }
    }
    if let Some(h) = cur {
        out.push(h);
    }
    let _ = (left_len, right_len);
    out
}

/// The hunks of an aligned diff: one per run of non-Equal rows. A side
/// without a line in the run starts after its line in the Equal row before
/// the run (0 at the top). Gives the same hunks as [`hunks_of`] on the edits
/// the rows were aligned from, with no diff.
pub fn hunks_of_rows(rows: &[AlignedRow]) -> Vec<Hunk> {
    let mut out = Vec::new();
    // The first left and right line after the last Equal row.
    let (mut next_l, mut next_r) = (0usize, 0usize);
    let mut cur: Option<Hunk> = None;
    for r in rows {
        if r.kind == RowKind::Equal {
            out.extend(cur.take());
            next_l = r.left.map_or(next_l, |l| l + 1);
            next_r = r.right.map_or(next_r, |x| x + 1);
            continue;
        }
        let h = cur.get_or_insert(Hunk {
            left: next_l,
            left_len: 0,
            right: next_r,
            right_len: 0,
        });
        if let Some(l) = r.left {
            h.left = if h.left_len == 0 { l } else { h.left.min(l) };
            h.left_len += 1;
        }
        if let Some(x) = r.right {
            h.right = if h.right_len == 0 { x } else { h.right.min(x) };
            h.right_len += 1;
        }
    }
    out.extend(cur);
    out
}

/// The hunk of diff row `row`: `None` on an Equal row. `blocks` are the
/// rows' block starts (`diff::difference_blocks`) and `hunks` their
/// [`hunks_of_rows`]; nothing is diffed.
pub fn hunk_at_row(
    rows: &[AlignedRow],
    blocks: &[usize],
    hunks: &[Hunk],
    row: usize,
) -> Option<Hunk> {
    if rows.get(row)?.kind == RowKind::Equal {
        return None;
    }
    let i = blocks.partition_point(|&b| b <= row).checked_sub(1)?;
    hunks.get(i).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::textfile::{Encoding, SaveError};

    fn doc() -> DiffDoc {
        DiffDoc::from_bytes(b"a\nb\nc\nd\ne\n", b"a\nB\nc\nd\nx\ny\ne\n")
    }

    fn hunk(d: &DiffDoc, i: usize) -> Hunk {
        d.hunks(&DiffOptions::default())[i]
    }

    #[test]
    fn hunks_and_block_ops() {
        let o = DiffOptions::default();
        let d = doc();
        let h = d.hunks(&o);
        assert_eq!(
            h,
            [
                Hunk {
                    left: 1,
                    left_len: 1,
                    right: 1,
                    right_len: 1
                },
                Hunk {
                    left: 4,
                    left_len: 0,
                    right: 4,
                    right_len: 2
                },
            ]
        );
        let mut x = d.clone();
        x.apply(h[0], BlockOp::UseLeftBlock);
        assert_eq!(x.right_bytes().unwrap(), b"a\nb\nc\nd\nx\ny\ne\n");
        let mut x = d.clone();
        x.apply(h[0], BlockOp::UseBothLeftFirst);
        assert_eq!(x.right_texts()[1..3], ["b", "B"]);
        let mut x = d.clone();
        x.apply(h[0], BlockOp::UseBothRightFirst);
        assert_eq!(x.right_texts()[1..3], ["B", "b"]);
        let mut x = d.clone();
        x.apply(h[1], BlockOp::ReplaceLeftByRight);
        assert_eq!(x.left_bytes().unwrap(), b"a\nb\nc\nd\nx\ny\ne\n");
        assert!(x.left_modified && !x.right_modified);
        let mut x = d.clone();
        x.apply(h[0], BlockOp::PrependRightToLeft);
        assert_eq!(x.left_texts()[1..3], ["B", "b"]);
        let mut x = d.clone();
        x.apply(h[0], BlockOp::AppendRightToLeft);
        assert_eq!(x.left_texts()[1..3], ["b", "B"]);
        let mut x = d.clone();
        x.use_left_file();
        assert!(x.hunks(&o).is_empty());
    }

    #[test]
    fn marks_survive_and_leave_only_marked() {
        let o = DiffOptions::default();
        let mut d = doc();
        let h = d.hunks(&o);
        d.mark(h[1], true);
        assert!(d.is_marked(h[1]) && !d.is_marked(h[0]));
        let mut from_rows = d.clone();
        d.leave_only_marked(&h);
        assert_eq!(d.right_bytes().unwrap(), b"a\nb\nc\nd\nx\ny\ne\n");
        // The hunks of the shown diff's rows give the same result.
        let (a, b) = (from_rows.left_texts(), from_rows.right_texts());
        let rows = diff::align(&diff::diff_lines(&a, &b, &o), &a, &b);
        let shown = hunks_of_rows(&rows);
        from_rows.leave_only_marked(&shown);
        assert_eq!(from_rows.right_bytes().unwrap(), d.right_bytes().unwrap());
        // Marks shift when an earlier block grows.
        let mut d = doc();
        let h = d.hunks(&o);
        d.mark(h[1], true);
        d.apply(h[0], BlockOp::UseBothLeftFirst);
        assert!(
            d.marks.contains(&5) && d.marks.contains(&6),
            "{:?}",
            d.marks
        );
        d.mark(h[1], false);
    }

    #[test]
    fn latin1_hunk_from_the_other_side_keeps_every_other_byte() {
        let left = b"caf\xE9\nna\xEFve \x80\nend\n";
        let right = b"caf\xE9\nNA\xCFVE\nend\n";
        let mut d = DiffDoc::from_bytes(left, right);
        d.apply(hunk(&d, 0), BlockOp::UseLeftBlock);
        let out = d.right_bytes().unwrap();
        assert_eq!(out, left);
        assert!(!out.windows(3).any(|w| w == b"\xEF\xBF\xBD"));
        // The other direction leaves the right file untouched.
        let mut d = DiffDoc::from_bytes(left, right);
        d.apply(hunk(&d, 0), BlockOp::ReplaceLeftByRight);
        assert_eq!(d.left_bytes().unwrap(), right);
        assert_eq!(d.right_bytes().unwrap(), right);
    }

    #[test]
    fn copied_lines_take_the_destination_line_ending() {
        // CRLF is the right file's usual terminator; one line ends in LF.
        let left = b"a\nb\nc\nd\n";
        let right = b"a\r\nB\r\nc\nd\r\n";
        let mut d = DiffDoc::from_bytes(left, right);
        d.apply(hunk(&d, 0), BlockOp::UseLeftBlock);
        assert_eq!(d.right_bytes().unwrap(), b"a\r\nb\r\nc\nd\r\n");
        // A destination without a terminator of its own takes the other side's.
        let mut d = DiffDoc::from_bytes(b"x\r\ny\r\n", b"z");
        d.use_left_file();
        assert_eq!(d.right_bytes().unwrap(), b"x\r\ny");
        // Neither side has one: LF.
        let mut d = DiffDoc::from_bytes(b"x", b"y");
        d.apply(hunk(&d, 0), BlockOp::UseBothLeftFirst);
        assert_eq!(d.right_bytes().unwrap(), b"x\ny");
    }

    #[test]
    fn a_file_without_a_final_newline_does_not_gain_one() {
        let right = b"a\nB\nc\nD";
        // A block in the middle.
        let mut d = DiffDoc::from_bytes(b"a\nb\nc\nD\n", right);
        d.apply(hunk(&d, 0), BlockOp::UseLeftBlock);
        assert_eq!(d.right_bytes().unwrap(), b"a\nb\nc\nD");
        // A block that replaces the last line.
        let mut d = DiffDoc::from_bytes(b"a\nB\nc\nd\n", right);
        d.apply(hunk(&d, 0), BlockOp::UseLeftBlock);
        assert_eq!(d.right_bytes().unwrap(), b"a\nB\nc\nd");
        // A block appended after the last line.
        let mut d = DiffDoc::from_bytes(b"a\nB\nc\nD\ne\n", right);
        d.apply(hunk(&d, 0), BlockOp::UseLeftBlock);
        assert_eq!(d.right_bytes().unwrap(), b"a\nB\nc\nD\ne");
        let mut d = DiffDoc::from_bytes(b"a\nB\nc\nD\ne\n", right);
        d.use_left_file();
        assert_eq!(d.right_bytes().unwrap(), b"a\nB\nc\nD\ne");
    }

    #[test]
    fn a_file_with_a_final_newline_keeps_it() {
        let mut d = DiffDoc::from_bytes(b"a\nB", b"a\nb\n");
        d.apply(hunk(&d, 0), BlockOp::UseLeftBlock);
        assert_eq!(d.right_bytes().unwrap(), b"a\nB\n");
        // An empty file takes the other side's final-newline state.
        let mut d = DiffDoc::from_bytes(b"a\nb", b"");
        d.use_left_file();
        assert_eq!(d.right_bytes().unwrap(), b"a\nb");
        let mut d = DiffDoc::from_bytes(b"", b"a\r\nb\r\n");
        d.use_right_file();
        assert_eq!(d.left_bytes().unwrap(), b"a\r\nb\r\n");
    }

    #[test]
    fn lines_from_another_encoding_are_converted_or_refused() {
        let left = "x\né and €\n→\n".as_bytes();
        let right = b"x\nold\nold2\n";
        let mut right1252 = right.to_vec();
        right1252.extend_from_slice(b"\xFF\n");
        let mut d = DiffDoc::from_bytes(left, &right1252);
        assert_eq!(d.right.encoding, Encoding::Windows1252);
        let h = hunk(&d, 0);
        assert_eq!((h.left, h.left_len, h.right, h.right_len), (1, 2, 1, 3));
        // Only the first copied line: "é and €".
        let one = Hunk { left_len: 1, ..h };
        let mut x = d.clone();
        x.apply(one, BlockOp::UseLeftBlock);
        assert_eq!(x.right_bytes().unwrap(), b"x\n\xE9 and \x80\n");
        d.apply(h, BlockOp::UseLeftBlock);
        assert_eq!(
            d.right_bytes(),
            Err(SaveError::Unencodable {
                line: 3,
                encoding: Encoding::Windows1252
            })
        );
    }
}

#[cfg(test)]
mod row_hunk_tests {
    use super::*;
    use crate::diff::{AlignedRow, RowKind, Whitespace, align, diff_lines, difference_blocks};

    const PAIRS: &[(&str, &str)] = &[
        ("a\nb\nc\n", "a\nB\nc\n"),
        ("a\nb\n", "x\ny\na\nb\n"),
        ("a\nb\n", "a\nb\nx\ny\n"),
        ("", "x\ny\n"),
        ("x\ny\n", ""),
        ("x\na\nb\n", "a\nb\n"),
        ("a\nb\nx\n", "a\nb\n"),
        ("a\nb\nc\nd\ne\nf\n", "a\nB\nnew\nd\nf\n"),
        ("a\n  b c\nC\nd\n", "a\nb  c\nc\nd\nq\n"),
        ("one\ntwo\nthree\nfour\n", "one\nTWO\n three\nfive\nsix\n"),
    ];

    fn options() -> [DiffOptions; 3] {
        [
            DiffOptions::default(),
            DiffOptions {
                whitespace: Whitespace::IgnoreAll,
                ..Default::default()
            },
            DiffOptions {
                ignore_case: true,
                ..Default::default()
            },
        ]
    }

    fn rows(d: &DiffDoc, o: &DiffOptions) -> Vec<AlignedRow> {
        let (a, b) = (d.left_texts(), d.right_texts());
        align(&diff_lines(&a, &b, o), &a, &b)
    }

    #[test]
    fn hunks_from_rows_match_the_hunks_of_a_diff() {
        for (l, r) in PAIRS {
            let d = DiffDoc::from_bytes(l.as_bytes(), r.as_bytes());
            for o in options() {
                assert_eq!(
                    hunks_of_rows(&rows(&d, &o)),
                    d.hunks(&o),
                    "{l:?} / {r:?} with {o:?}"
                );
            }
        }
    }

    #[test]
    fn hunk_at_row_finds_the_block_of_every_row() {
        for (l, r) in PAIRS {
            let d = DiffDoc::from_bytes(l.as_bytes(), r.as_bytes());
            for o in options() {
                let rows = rows(&d, &o);
                let blocks = difference_blocks(&rows);
                let hunks = hunks_of_rows(&rows);
                for (i, row) in rows.iter().enumerate() {
                    let found = hunk_at_row(&rows, &blocks, &hunks, i);
                    if row.kind == RowKind::Equal {
                        assert_eq!(found, None);
                        continue;
                    }
                    let h = found.expect("a hunk for a row in a block");
                    let in_left = row
                        .left
                        .is_some_and(|x| x >= h.left && x < h.left + h.left_len);
                    let in_right = row
                        .right
                        .is_some_and(|x| x >= h.right && x < h.right + h.right_len);
                    assert!(in_left || in_right, "row {i} of {l:?} / {r:?}: {h:?}");
                }
                assert_eq!(hunk_at_row(&rows, &blocks, &hunks, rows.len()), None);
            }
        }
    }
}

#[cfg(test)]
mod file_check_tests {
    use super::*;

    #[test]
    fn binary_files_are_found_from_their_head() {
        let mut head = vec![b'a'; 8000];
        head[0] = 0;
        assert_eq!(check_file(8000, &head), FileCheck::Binary);
        head[0] = b'a';
        head[7999] = 0;
        assert_eq!(check_file(8000, &head), FileCheck::Binary);
        // A NUL only at byte 8000 or later is not in the head.
        head[7999] = b'a';
        assert_eq!(check_file(9000, &head), FileCheck::Text);
        assert_eq!(check_file(0, b""), FileCheck::Text);
    }

    #[test]
    fn unicode_files_with_a_byte_order_mark_are_text() {
        let utf16le = b"\xFF\xFEa\x00\n\x00";
        let utf16be = b"\xFE\xFF\x00a\x00\n";
        let utf32le = b"\xFF\xFE\x00\x00a\x00\x00\x00";
        let utf32be = b"\x00\x00\xFE\xFF\x00\x00\x00a";
        for head in [&utf16le[..], utf16be, utf32le, utf32be] {
            assert_eq!(check_file(head.len() as u64, head), FileCheck::Text);
        }
    }

    #[test]
    fn large_and_too_big_files_are_found_from_their_size() {
        assert_eq!(check_file(LARGE_FILE_BYTES, b"a"), FileCheck::Text);
        assert_eq!(check_file(LARGE_FILE_BYTES + 1, b"a"), FileCheck::Large);
        assert_eq!(check_file(MAX_FILE_BYTES - 1, b"a"), FileCheck::Large);
        assert_eq!(check_file(MAX_FILE_BYTES, b"a"), FileCheck::TooBig);
        assert_eq!(check_file(MAX_FILE_BYTES, b"a\0"), FileCheck::TooBig);
        // A binary file is binary whatever its size below the limit.
        assert_eq!(check_file(LARGE_FILE_BYTES + 1, b"\0"), FileCheck::Binary);
        assert_eq!(MAX_FILE_BYTES, 2_147_483_647);
        assert_eq!(LARGE_FILE_BYTES, 20_971_520);
    }
}

#[cfg(test)]
mod identical_note_tests {
    use super::*;
    use crate::diff::Whitespace;

    const HEAD: &str =
        "The text is identical, but the files do not match!\nThe following differences were found:";

    fn note(a: &[u8], b: &[u8], whitespace: Whitespace) -> Option<String> {
        let o = DiffOptions {
            whitespace,
            ..DiffOptions::default()
        };
        identical_note(&TextFile::load(a), &TextFile::load(b), &o)
    }

    #[test]
    fn names_each_difference_found() {
        assert_eq!(
            note(b"a b\n", b"a  b\n", Whitespace::IgnoreChanges),
            Some(format!("{HEAD}\nWhitespace changes (tabs, spaces)"))
        );
        assert_eq!(
            note(b"a\n", b"\xEF\xBB\xBFa\n", Whitespace::Compare),
            Some(format!("{HEAD}\nEncoding (UTF-8, UTF-8 BOM)"))
        );
        assert_eq!(
            note(b"a\r\nb\r\n", b"a\nb\n", Whitespace::Compare),
            Some(format!("{HEAD}\nNewlines"))
        );
        assert_eq!(
            note(b"\ta\r\n", b"\xEF\xBB\xBF  a\n", Whitespace::IgnoreAll),
            Some(format!(
                "{HEAD}\nWhitespace changes (tabs, spaces)\nEncoding (UTF-8, UTF-8 BOM)\nNewlines"
            ))
        );
    }

    #[test]
    fn identical_files_have_no_note() {
        assert_eq!(note(b"a\nb\n", b"a\nb\n", Whitespace::Compare), None);
        assert_eq!(note(b"", b"", Whitespace::Compare), None);
        // Case is not a whitespace change.
        let o = DiffOptions {
            ignore_case: true,
            ..DiffOptions::default()
        };
        let (a, b) = (TextFile::load(b"A\n"), TextFile::load(b"a\n"));
        assert_eq!(identical_note(&a, &b, &o), None);
    }
}
