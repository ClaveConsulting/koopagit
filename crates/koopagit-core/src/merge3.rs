//! Three-way merge of BASE / MINE / THEIRS into chunks, for the conflict
//! editor (TortoiseGitMerge's `DiffData::Load` runs svn's diff3 the same way).
//!
//! Base is diffed against mine and against theirs with the two-way view's
//! histogram diff ([`diff::diff_lines`]). The changed regions of both diffs
//! are merged on base: regions that overlap or touch form one chunk.

use std::borrow::Cow;
use std::ops::Range;

use crate::diff::{self, DiffOptions};
use crate::mergeview::{Hunk, hunks_of};
use crate::textfile::{Eol, TextFile};

/// How a chunk of the three files differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkKind {
    /// The same lines in all three files (under the options).
    Unchanged,
    /// Changed by mine only.
    Mine,
    /// Changed by theirs only.
    Theirs,
    /// Changed by both to exactly the same lines.
    Both,
    /// Changed by both, differently.
    Conflict,
}

/// A run of lines in each file. The chunks of a merge cover the three files
/// in order, with no gaps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub kind: ChunkKind,
    pub base: Range<usize>,
    pub mine: Range<usize>,
    pub theirs: Range<usize>,
}

/// Appended to the text of a last line that has no terminator, so that it
/// compares as different from the same text with one. A line's text never
/// holds a line feed, and the diff options leave a trailing one alone.
pub const NO_EOL: char = '\n';

/// The merge inputs of a file: each line's text, with [`NO_EOL`] after an
/// unterminated last line.
pub fn keys(file: &TextFile) -> Vec<Cow<'_, str>> {
    file.lines
        .iter()
        .map(|l| {
            if l.eol == Eol::None {
                Cow::Owned(format!("{}{NO_EOL}", l.text))
            } else {
                Cow::Borrowed(l.text.as_str())
            }
        })
        .collect()
}

/// [`merge3`] on three loaded files, through [`keys`].
pub fn merge3_files(
    base: &TextFile,
    mine: &TextFile,
    theirs: &TextFile,
    opts: &DiffOptions,
) -> Vec<Chunk> {
    let (b, m, t) = (keys(base), keys(mine), keys(theirs));
    let b: Vec<&str> = b.iter().map(|s| s.as_ref()).collect();
    let m: Vec<&str> = m.iter().map(|s| s.as_ref()).collect();
    let t: Vec<&str> = t.iter().map(|s| s.as_ref()).collect();
    merge3(&b, &m, &t, opts)
}

/// Merges `mine` and `theirs`, both changed from `base`.
pub fn merge3(base: &[&str], mine: &[&str], theirs: &[&str], opts: &DiffOptions) -> Vec<Chunk> {
    let hm = hunks_of(&diff::diff_lines(base, mine, opts), base.len(), mine.len());
    let ht = hunks_of(
        &diff::diff_lines(base, theirs, opts),
        base.len(),
        theirs.len(),
    );
    // The next hunk of each side, and each side's line offset from base
    // outside its hunks.
    let (mut im, mut it) = (0usize, 0usize);
    let (mut dm, mut dt) = (0isize, 0isize);
    let at = |b: usize, d: isize| b.checked_add_signed(d).unwrap_or(0);
    let mut out = Vec::new();
    let unchanged = |out: &mut Vec<Chunk>, from: usize, to: usize, dm: isize, dt: isize| {
        if from < to {
            out.push(Chunk {
                kind: ChunkKind::Unchanged,
                base: from..to,
                mine: at(from, dm)..at(to, dm),
                theirs: at(from, dt)..at(to, dt),
            });
        }
    };
    let mut pos = 0;
    while let Some(start) = [hm.get(im), ht.get(it)]
        .into_iter()
        .flatten()
        .map(|h| h.left)
        .min()
    {
        unchanged(&mut out, pos, start, dm, dt);
        // Take every hunk of either side that overlaps or touches the chunk.
        let (m0, t0) = (im, it);
        let mut end = start;
        loop {
            let mut grew = false;
            for (hunks, i) in [(&hm, &mut im), (&ht, &mut it)] {
                if let Some(h) = hunks.get(*i)
                    && h.left <= end
                {
                    end = end.max(h.left + h.left_len);
                    *i += 1;
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        let shift = |hunks: &[Hunk]| -> isize {
            hunks
                .iter()
                .map(|h| h.right_len as isize - h.left_len as isize)
                .sum()
        };
        let mine_range = at(start, dm)..at(end, dm + shift(&hm[m0..im]));
        let theirs_range = at(start, dt)..at(end, dt + shift(&ht[t0..it]));
        dm = mine_range.end as isize - end as isize;
        dt = theirs_range.end as isize - end as isize;
        let kind = match (im > m0, it > t0) {
            (true, false) => ChunkKind::Mine,
            (false, true) => ChunkKind::Theirs,
            _ if mine[mine_range.clone()] == theirs[theirs_range.clone()] => ChunkKind::Both,
            _ => ChunkKind::Conflict,
        };
        out.push(Chunk {
            kind,
            base: start..end,
            mine: mine_range,
            theirs: theirs_range,
        });
        pos = end;
    }
    unchanged(&mut out, pos, base.len(), dm, dt);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::Whitespace;
    use ChunkKind::*;

    /// A chunk as `(kind, base, mine, theirs)`.
    type Ranges = (ChunkKind, Range<usize>, Range<usize>, Range<usize>);

    fn lines(s: &str) -> Vec<&str> {
        diff::split_lines(s)
    }

    /// The chunks as `(kind, base, mine, theirs)`.
    fn merge(base: &str, mine: &str, theirs: &str) -> Vec<Ranges> {
        merge_with(base, mine, theirs, &DiffOptions::default())
    }

    fn merge_with(base: &str, mine: &str, theirs: &str, o: &DiffOptions) -> Vec<Ranges> {
        let (b, m, t) = (lines(base), lines(mine), lines(theirs));
        let chunks = merge3(&b, &m, &t, o);
        check_cover(&chunks, b.len(), m.len(), t.len());
        chunks
            .into_iter()
            .map(|c| (c.kind, c.base, c.mine, c.theirs))
            .collect()
    }

    /// The chunks cover all three files in order, with no gaps and no empty chunk.
    fn check_cover(chunks: &[Chunk], b: usize, m: usize, t: usize) {
        let (mut ib, mut im, mut it) = (0, 0, 0);
        for c in chunks {
            assert_eq!((c.base.start, c.mine.start, c.theirs.start), (ib, im, it));
            assert!(!(c.base.is_empty() && c.mine.is_empty() && c.theirs.is_empty()));
            (ib, im, it) = (c.base.end, c.mine.end, c.theirs.end);
        }
        assert_eq!((ib, im, it), (b, m, t));
    }

    #[test]
    fn clean_merge_takes_each_side_change() {
        assert_eq!(
            merge("a\nb\nc\nd\ne\n", "A\nb\nc\nd\ne\n", "a\nb\nc\nd\nE\n"),
            [
                (Mine, 0..1, 0..1, 0..1),
                (Unchanged, 1..4, 1..4, 1..4),
                (Theirs, 4..5, 4..5, 4..5),
            ]
        );
    }

    #[test]
    fn different_changes_of_one_line_conflict() {
        assert_eq!(
            merge("a\nb\nc\n", "a\nM\nc\n", "a\nT1\nT2\nc\n"),
            [
                (Unchanged, 0..1, 0..1, 0..1),
                (Conflict, 1..2, 1..2, 1..3),
                (Unchanged, 2..3, 2..3, 3..4),
            ]
        );
    }

    #[test]
    fn the_same_change_on_both_sides_is_both() {
        assert_eq!(
            merge("a\nb\nc\n", "a\nX\nc\n", "a\nX\nc\n"),
            [
                (Unchanged, 0..1, 0..1, 0..1),
                (Both, 1..2, 1..2, 1..2),
                (Unchanged, 2..3, 2..3, 2..3),
            ]
        );
    }

    #[test]
    fn a_deletion_the_other_side_leaves_is_merged() {
        assert_eq!(
            merge("a\nb\nc\nd\n", "a\nd\n", "a\nb\nc\nd\n"),
            [
                (Unchanged, 0..1, 0..1, 0..1),
                (Mine, 1..3, 1..1, 1..3),
                (Unchanged, 3..4, 1..2, 3..4),
            ]
        );
    }

    #[test]
    fn a_deletion_the_other_side_changes_conflicts() {
        assert_eq!(
            merge("a\nb\nc\nd\n", "a\nb\nC\nd\n", "a\nd\n"),
            [
                (Unchanged, 0..1, 0..1, 0..1),
                (Conflict, 1..3, 1..3, 1..1),
                (Unchanged, 3..4, 3..4, 1..2),
            ]
        );
    }

    #[test]
    fn two_insertions_at_the_same_place_are_one_chunk() {
        assert_eq!(
            merge("a\nb\n", "a\nm\nb\n", "a\nt\nb\n"),
            [
                (Unchanged, 0..1, 0..1, 0..1),
                (Conflict, 1..1, 1..2, 1..2),
                (Unchanged, 1..2, 2..3, 2..3),
            ]
        );
    }

    #[test]
    fn changes_on_adjacent_lines_are_one_conflict() {
        assert_eq!(
            merge("a\nb\nc\nd\n", "a\nB\nc\nd\n", "a\nb\nC\nd\n"),
            [
                (Unchanged, 0..1, 0..1, 0..1),
                (Conflict, 1..3, 1..3, 1..3),
                (Unchanged, 3..4, 3..4, 3..4),
            ]
        );
    }

    #[test]
    fn a_chain_of_touching_changes_is_one_chunk() {
        // mine 1, theirs 2, mine 3: all touch, so one chunk.
        assert_eq!(
            merge("a\nb\nc\nd\ne\n", "a\nB\nc\nD\ne\n", "a\nb\nC\nd\ne\n"),
            [
                (Unchanged, 0..1, 0..1, 0..1),
                (Conflict, 1..4, 1..4, 1..4),
                (Unchanged, 4..5, 4..5, 4..5),
            ]
        );
    }

    #[test]
    fn crlf_mine_against_lf_base_and_theirs_has_no_difference() {
        let base = TextFile::load(b"a\nb\nc\n");
        let mine = TextFile::load(b"a\r\nb\r\nc\r\n");
        let theirs = TextFile::load(b"a\nb\nc\n");
        let chunks = merge3_files(&base, &mine, &theirs, &DiffOptions::default());
        assert_eq!(
            chunks,
            [Chunk {
                kind: Unchanged,
                base: 0..3,
                mine: 0..3,
                theirs: 0..3
            }]
        );
    }

    fn merge_files(base: &[u8], mine: &[u8], theirs: &[u8]) -> Vec<(ChunkKind, Range<usize>)> {
        let (base, mine, theirs) = (
            TextFile::load(base),
            TextFile::load(mine),
            TextFile::load(theirs),
        );
        let chunks = merge3_files(&base, &mine, &theirs, &DiffOptions::default());
        check_cover(
            &chunks,
            base.lines.len(),
            mine.lines.len(),
            theirs.lines.len(),
        );
        chunks.into_iter().map(|c| (c.kind, c.base)).collect()
    }

    #[test]
    fn a_mine_without_a_final_newline_merges() {
        // Theirs changes the first line, mine appends a line without a terminator.
        assert_eq!(
            merge_files(b"a\nb\n", b"a\nb\nc", b"A\nb\n"),
            [(Theirs, 0..1), (Unchanged, 1..2), (Mine, 2..2)]
        );
    }

    #[test]
    fn a_change_of_only_the_final_newline_is_a_change() {
        assert_eq!(
            merge_files(b"a\nb\n", b"a\nb", b"a\nb\n"),
            [(Unchanged, 0..1), (Mine, 1..2)]
        );
        // Both drop it: the same change.
        assert_eq!(
            merge_files(b"a\nb\n", b"a\nb", b"a\nb"),
            [(Unchanged, 0..1), (Both, 1..2)]
        );
        // One drops it, the other changes the line: a conflict.
        assert_eq!(
            merge_files(b"a\nb\n", b"a\nb", b"a\nB\n"),
            [(Unchanged, 0..1), (Conflict, 1..2)]
        );
    }

    #[test]
    fn an_empty_base_is_add_add() {
        assert_eq!(merge("", "x\ny\n", "x\ny\n"), [(Both, 0..0, 0..2, 0..2)]);
        assert_eq!(merge("", "x\n", "y\n"), [(Conflict, 0..0, 0..1, 0..1)]);
        assert_eq!(merge("", "", ""), []);
        assert_eq!(merge("", "", "y\n"), [(Theirs, 0..0, 0..0, 0..1)]);
    }

    #[test]
    fn options_turn_a_change_into_unchanged() {
        let ws = DiffOptions {
            whitespace: Whitespace::IgnoreAll,
            ..Default::default()
        };
        assert_eq!(
            merge_with("a b\nc\n", "ab\nc\n", "a b\nC\n", &ws),
            [(Unchanged, 0..1, 0..1, 0..1), (Theirs, 1..2, 1..2, 1..2)]
        );
        let changes = DiffOptions {
            whitespace: Whitespace::IgnoreChanges,
            ..Default::default()
        };
        assert_eq!(
            merge_with("a b\n", "a  b \n", "a b\n", &changes),
            [(Unchanged, 0..1, 0..1, 0..1)]
        );
        let case = DiffOptions {
            ignore_case: true,
            ..Default::default()
        };
        assert_eq!(
            merge_with("abc\n", "ABC\n", "abc\n", &case),
            [(Unchanged, 0..1, 0..1, 0..1)]
        );
        // Both changed, equal only under the option: still a conflict.
        assert_eq!(
            merge_with("x\n", "abc\n", "ABC\n", &case),
            [(Conflict, 0..1, 0..1, 0..1)]
        );
    }

    #[test]
    fn options_keep_the_missing_final_newline_a_change() {
        let base = TextFile::load(b"a b\n");
        let mine = TextFile::load(b"a b");
        let theirs = TextFile::load(b"a b\n");
        for whitespace in [Whitespace::IgnoreAll, Whitespace::IgnoreChanges] {
            let o = DiffOptions {
                whitespace,
                ignore_case: true,
                ..Default::default()
            };
            let chunks = merge3_files(&base, &mine, &theirs, &o);
            assert_eq!(chunks.len(), 1);
            assert_eq!(chunks[0].kind, Mine, "{whitespace:?}");
        }
    }
}
