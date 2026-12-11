//! Bounded-cost access to very long lines: a `LineCols` index keeps a
//! checkpoint every `CHECKPOINT` characters, so a char's byte offset or
//! display column, or the char at a display column, costs at most one
//! checkpoint's walk instead of a walk from the line's start.

use crate::diff::tab_cols;

/// Characters a display line may have before it counts as long: longer
/// lines are indexed and only the part in view is drawn.
pub const LONG_LINE_COLS: usize = 4096;

/// Characters between two checkpoints of a `LineCols`.
pub const CHECKPOINT: usize = 256;

/// The display column after char `c` that starts at column `col`, with
/// `tab`-column stops.
fn advance(col: usize, c: char, tab: usize) -> usize {
    col + if c == '\t' { tab_cols(col, tab) } else { 1 }
}

/// The index of one line: its char count and, for every `CHECKPOINT`-th
/// char, its byte offset and display column (tabs to `tab`-column stops).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineCols {
    len: usize,
    /// `(byte, col)` of char `k * CHECKPOINT`.
    marks: Vec<(usize, usize)>,
    /// The tab size the columns were counted with.
    tab: usize,
}

impl LineCols {
    pub fn new(line: &str, tab: usize) -> Self {
        let mut marks = Vec::with_capacity(line.len() / CHECKPOINT + 1);
        let mut col = 0;
        let mut len = 0usize;
        for (b, c) in line.char_indices() {
            if len.is_multiple_of(CHECKPOINT) {
                marks.push((b, col));
            }
            col = advance(col, c, tab);
            len += 1;
        }
        LineCols { len, marks, tab }
    }

    /// The line's char count.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The checkpoint at or before char `ch` (clamped to the line):
    /// `(char, byte, col)`.
    fn mark_before(&self, ch: usize) -> (usize, usize, usize) {
        let ch = ch.min(self.len);
        match self.marks.get(ch / CHECKPOINT) {
            Some(&(b, col)) => ((ch / CHECKPOINT) * CHECKPOINT, b, col),
            // `ch == len`, a multiple of CHECKPOINT: start from the last one.
            None => match self.marks.last() {
                Some(&(b, col)) => ((self.marks.len() - 1) * CHECKPOINT, b, col),
                None => (0, 0, 0),
            },
        }
    }

    /// The byte offset of char `ch`; the line's length at or past the end.
    pub fn byte_of(&self, line: &str, ch: usize) -> usize {
        let (k, b, _) = self.mark_before(ch);
        line[b..]
            .char_indices()
            .nth(ch.min(self.len) - k)
            .map_or(line.len(), |(i, _)| b + i)
    }

    /// As `diff::display_col`: the display column where char `ch` starts.
    pub fn display_col(&self, line: &str, ch: usize) -> usize {
        let (k, b, col) = self.mark_before(ch);
        line[b..]
            .chars()
            .take(ch.min(self.len) - k)
            .fold(col, |col, c| advance(col, c, self.tab))
    }

    /// As `diff::char_at_col`: the char boundary nearest display column
    /// `col`, a tie going to the earlier one; the char count past the end.
    pub fn char_at_col(&self, line: &str, col: usize) -> usize {
        // The last checkpoint at or before `col`: no char before it ends
        // after `col`, so the walk from there finds what a full walk finds.
        let m = self.marks.partition_point(|&(_, c)| c <= col).max(1) - 1;
        let Some(&(b, mut at)) = self.marks.get(m) else {
            return 0;
        };
        let mut ch = m * CHECKPOINT;
        for c in line[b..].chars() {
            let next = advance(at, c, self.tab);
            if next > col {
                return if col - at <= next - col { ch } else { ch + 1 };
            }
            at = next;
            ch += 1;
        }
        ch
    }
}

/// A line and its index when it has one: the one way the pane asks a line
/// for its length, byte offsets and columns. Without an index the line is
/// short and is walked, with `tab`-column stops.
#[derive(Debug, Clone, Copy)]
pub struct Line<'a> {
    pub text: &'a str,
    pub cols: Option<&'a LineCols>,
    /// The tab size of the walk; an index keeps its own.
    pub tab: usize,
}

impl<'a> Line<'a> {
    pub fn plain(text: &'a str, tab: usize) -> Self {
        Line {
            text,
            cols: None,
            tab,
        }
    }

    /// The char count.
    pub fn len(&self) -> usize {
        match self.cols {
            Some(ix) => ix.len(),
            None => self.text.chars().count(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The byte offset of char `ch`; the text's length at or past the end.
    pub fn byte_of(&self, ch: usize) -> usize {
        match self.cols {
            Some(ix) => ix.byte_of(self.text, ch),
            None => self
                .text
                .char_indices()
                .nth(ch)
                .map_or(self.text.len(), |(b, _)| b),
        }
    }

    pub fn display_col(&self, ch: usize) -> usize {
        match self.cols {
            Some(ix) => ix.display_col(self.text, ch),
            None => crate::diff::display_col(self.text, ch, self.tab),
        }
    }

    pub fn char_at_col(&self, col: usize) -> usize {
        match self.cols {
            Some(ix) => ix.char_at_col(self.text, col),
            None => crate::diff::char_at_col(self.text, col, self.tab),
        }
    }
}

/// Where "Wrap long lines" cuts `display` (a display line, tabs expanded)
/// into screen rows of at most `width` chars (at least 1): the char index
/// where each row after the first starts. A row breaks after the last space
/// that fits, or at `width` chars when none does. A line of `width` chars or
/// fewer gives no break. One pass over the chars.
pub fn wrap_starts(display: &str, width: usize) -> Vec<usize> {
    let width = width.max(1);
    let mut starts = Vec::new();
    let mut start = 0;
    // The last space at or after `start`.
    let mut space: Option<usize> = None;
    for (i, c) in display.chars().enumerate() {
        if i - start == width {
            // Char `i` would not fit: no space lies between `start` and `i`
            // after the break, so the next row is shorter than `width`.
            start = space.map_or(i, |k| k + 1);
            space = None;
            starts.push(start);
        }
        if c == ' ' {
            space = Some(i);
        }
    }
    starts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{char_at_col, display_col};

    fn samples() -> Vec<String> {
        let tabs: String = (0..700)
            .map(|i| match i % 9 {
                0 => '\t',
                3 => 'æ',
                5 => '€',
                7 => '𝄞',
                _ => 'x',
            })
            .collect();
        let plain = "abcdefghij".repeat(80);
        vec![
            tabs,
            plain,
            String::new(),
            "\t".repeat(CHECKPOINT * 2),
            "é".repeat(CHECKPOINT),
        ]
    }

    #[test]
    fn index_answers_as_a_full_walk() {
        for tab in [2, 4, 8] {
            for line in samples() {
                let ix = LineCols::new(&line, tab);
                let n = line.chars().count();
                assert_eq!(ix.len(), n);
                let full = Line::plain(&line, tab);
                let fast = Line {
                    text: &line,
                    cols: Some(&ix),
                    tab,
                };
                for ch in 0..=n + 3 {
                    let want = line.char_indices().nth(ch).map_or(line.len(), |(b, _)| b);
                    assert_eq!(ix.byte_of(&line, ch), want, "byte of {ch}");
                    assert_eq!(
                        ix.display_col(&line, ch),
                        display_col(&line, ch, tab),
                        "col {ch}, tab {tab}"
                    );
                    assert_eq!(fast.byte_of(ch), full.byte_of(ch));
                    assert_eq!(fast.display_col(ch), full.display_col(ch));
                }
                let width = display_col(&line, n, tab);
                for col in 0..=width + 5 {
                    assert_eq!(
                        ix.char_at_col(&line, col),
                        char_at_col(&line, col, tab),
                        "char at {col}, tab {tab}"
                    );
                    assert_eq!(fast.char_at_col(col), full.char_at_col(col));
                }
                assert_eq!(fast.len(), full.len());
            }
        }
    }

    #[test]
    fn tab_size_sets_the_columns() {
        let line = "\ta\tb";
        for (tab, cols) in [(2, [0, 2, 3, 4, 5]), (8, [0, 8, 9, 16, 17])] {
            let ix = LineCols::new(line, tab);
            let plain = Line::plain(line, tab);
            for (ch, &want) in cols.iter().enumerate() {
                assert_eq!(ix.display_col(line, ch), want);
                assert_eq!(plain.display_col(ch), want);
            }
            assert_eq!(ix.char_at_col(line, cols[3]), 3);
        }
    }

    #[test]
    fn checkpoints_bound_the_walk() {
        let line = "y".repeat(100_000);
        let ix = LineCols::new(&line, 4);
        assert_eq!(ix.marks.len(), 100_000usize.div_ceil(CHECKPOINT));
        assert_eq!(ix.byte_of(&line, 99_999), 99_999);
        assert_eq!(ix.char_at_col(&line, 77_777), 77_777);
    }
}

#[cfg(test)]
mod wrap_tests {
    use super::*;

    #[test]
    fn short_and_exact_lines_do_not_break() {
        assert!(wrap_starts("", 5).is_empty());
        assert!(wrap_starts("abc", 5).is_empty());
        assert!(wrap_starts("abcde", 5).is_empty());
        assert!(wrap_starts("ab de", 5).is_empty());
    }

    #[test]
    fn breaks_after_the_last_space_that_fits() {
        // "hello " / "world " / "foo"
        assert_eq!(wrap_starts("hello world foo", 8), [6, 12]);
        // Multi-byte chars count once.
        assert_eq!(wrap_starts("æø å æøå", 4), [3, 5]);
    }

    #[test]
    fn a_word_longer_than_the_row_breaks_at_the_width() {
        assert_eq!(wrap_starts("abcdefghij", 4), [4, 8]);
        assert_eq!(wrap_starts("ab abcdefgh", 4), [3, 7]);
        assert_eq!(wrap_starts("abc", 1), [1, 2]);
        assert_eq!(wrap_starts("a b", 1), [1, 2]);
        // A width of 0 counts as 1.
        assert_eq!(wrap_starts("ab", 0), [1]);
    }

    #[test]
    fn a_very_long_line_is_cheap() {
        let line = "x".repeat(100_000);
        let t = std::time::Instant::now();
        let starts = wrap_starts(&line, 80);
        assert_eq!(starts.len(), 1249);
        assert_eq!(starts[0], 80);
        let words = "ab ".repeat(33_334);
        let starts = wrap_starts(&words, 80);
        assert!(starts.windows(2).all(|w| w[1] - w[0] <= 80));
        assert!(t.elapsed() < std::time::Duration::from_secs(1));
    }
}
