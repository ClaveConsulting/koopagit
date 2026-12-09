//! Bounded-cost access to very long lines: a `LineCols` index keeps a
//! checkpoint every `CHECKPOINT` characters, so a char's byte offset or
//! display column, or the char at a display column, costs at most one
//! checkpoint's walk instead of a walk from the line's start.

use crate::diff::TAB_WIDTH;

/// Characters a display line may have before it counts as long: longer
/// lines are indexed and only the part in view is drawn.
pub const LONG_LINE_COLS: usize = 4096;

/// Characters between two checkpoints of a `LineCols`.
pub const CHECKPOINT: usize = 256;

/// The display column after char `c` that starts at column `col`.
fn advance(col: usize, c: char) -> usize {
    col + if c == '\t' {
        TAB_WIDTH - col % TAB_WIDTH
    } else {
        1
    }
}

/// The index of one line: its char count and, for every `CHECKPOINT`-th
/// char, its byte offset and display column (tabs to 4-column stops).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineCols {
    len: usize,
    /// `(byte, col)` of char `k * CHECKPOINT`.
    marks: Vec<(usize, usize)>,
}

impl LineCols {
    pub fn new(line: &str) -> Self {
        let mut marks = Vec::with_capacity(line.len() / CHECKPOINT + 1);
        let mut col = 0;
        let mut len = 0usize;
        for (b, c) in line.char_indices() {
            if len.is_multiple_of(CHECKPOINT) {
                marks.push((b, col));
            }
            col = advance(col, c);
            len += 1;
        }
        LineCols { len, marks }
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
            .fold(col, advance)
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
            let next = advance(at, c);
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
/// short and is walked.
#[derive(Debug, Clone, Copy)]
pub struct Line<'a> {
    pub text: &'a str,
    pub cols: Option<&'a LineCols>,
}

impl<'a> Line<'a> {
    pub fn plain(text: &'a str) -> Self {
        Line { text, cols: None }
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
            None => crate::diff::display_col(self.text, ch),
        }
    }

    pub fn char_at_col(&self, col: usize) -> usize {
        match self.cols {
            Some(ix) => ix.char_at_col(self.text, col),
            None => crate::diff::char_at_col(self.text, col),
        }
    }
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
        for line in samples() {
            let ix = LineCols::new(&line);
            let n = line.chars().count();
            assert_eq!(ix.len(), n);
            let full = Line::plain(&line);
            let fast = Line {
                text: &line,
                cols: Some(&ix),
            };
            for ch in 0..=n + 3 {
                let want = line.char_indices().nth(ch).map_or(line.len(), |(b, _)| b);
                assert_eq!(ix.byte_of(&line, ch), want, "byte of {ch}");
                assert_eq!(
                    ix.display_col(&line, ch),
                    display_col(&line, ch),
                    "col {ch}"
                );
                assert_eq!(fast.byte_of(ch), full.byte_of(ch));
                assert_eq!(fast.display_col(ch), full.display_col(ch));
            }
            let width = display_col(&line, n);
            for col in 0..=width + 5 {
                assert_eq!(
                    ix.char_at_col(&line, col),
                    char_at_col(&line, col),
                    "char at {col}"
                );
                assert_eq!(fast.char_at_col(col), full.char_at_col(col));
            }
            assert_eq!(fast.len(), full.len());
        }
    }

    #[test]
    fn checkpoints_bound_the_walk() {
        let line = "y".repeat(100_000);
        let ix = LineCols::new(&line);
        assert_eq!(ix.marks.len(), 100_000usize.div_ceil(CHECKPOINT));
        assert_eq!(ix.byte_of(&line, 99_999), 99_999);
        assert_eq!(ix.char_at_col(&line, 77_777), 77_777);
    }
}
