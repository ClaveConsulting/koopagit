//! Caret model of the diff pane: positions, selection and keyboard moves on
//! one side of a diff, independent of any GUI types.

use koopagit_core::diff::DEFAULT_TAB_SIZE;
use koopagit_core::diffload::{FileDiff, ViewRow, locate};
use koopagit_core::linecols::Line;

/// A caret position: `row` a diff row (`FileDiff::rows` index; a fold bar is
/// its `first` row), `ch` a char index into that side's raw line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub row: usize,
    pub ch: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Caret {
    pub pos: Pos,
    pub anchor: Pos,
    /// Display column kept by Up, Down, PgUp and PgDn.
    pub goal: Option<usize>,
}

impl Caret {
    pub fn at(pos: Pos) -> Caret {
        Caret {
            pos,
            anchor: pos,
            goal: None,
        }
    }

    /// The selected range, normalized; `None` when empty.
    pub fn selection(&self) -> Option<(Pos, Pos)> {
        if self.pos == self.anchor {
            None
        } else {
            Some((self.pos.min(self.anchor), self.pos.max(self.anchor)))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    Home,
    End,
    DocStart,
    DocEnd,
    PageUp(usize),
    PageDown(usize),
}

/// A list of rows the caret moves over: "the line at list row `i`".
///
/// A caret position's `row` is a caret row. For a plain list it is the list
/// row; a view that folds rows away (`SideView`) maps its caret rows to list
/// rows and back, and overrides the provided methods.
pub trait Lines {
    /// The raw line at list row `i`, with its long-line index; `None` for
    /// padding, a fold bar or past the end.
    fn line_at(&self, i: usize) -> Option<Line<'_>>;

    /// The number of list rows.
    fn rows(&self) -> usize;

    /// The list row showing caret row `row` (a hidden row: the row hiding
    /// it). Default: the same row, kept inside the list.
    fn list_row(&self, row: usize) -> usize {
        row.min(self.rows().saturating_sub(1))
    }

    /// The caret row of list row `i`. Default: the same row.
    fn diff_row(&self, i: usize) -> usize {
        i
    }

    /// The number of caret rows, hidden ones included. Default: `rows`.
    fn pos_rows(&self) -> usize {
        self.rows()
    }

    /// The line of caret row `row`, also when it is hidden; `None` for
    /// padding or past the end. Default: `line_at(row)`.
    fn row_line(&self, row: usize) -> Option<Line<'_>> {
        self.line_at(row)
    }

    /// Where "Select All" ends. Default: the end of the last list row.
    fn doc_end(&self) -> Pos {
        let last = self.rows().saturating_sub(1);
        Pos {
            row: self.diff_row(last),
            ch: self.len_at(last),
        }
    }

    /// (text line, char) of a caret position, for the copy: padding stands
    /// for the start of the next real line, or the end of the text.
    /// Default: caret rows are text lines.
    fn text_pos(&self, p: Pos) -> (usize, usize) {
        let n = self.pos_rows();
        if p.row < n {
            if self.row_line(p.row).is_some() {
                return (p.row, p.ch);
            }
            if let Some(j) = (p.row..n).find(|&j| self.row_line(j).is_some()) {
                return (j, 0);
            }
        }
        (n, 0)
    }

    /// Text line `i` for the copy. Default: `row_line(i)`.
    fn text_line(&self, i: usize) -> Option<Line<'_>> {
        self.row_line(i)
    }

    /// Raw text at list row `i`; `None` for padding, a fold bar or past the end.
    fn line(&self, i: usize) -> Option<&str> {
        self.line_at(i).map(|l| l.text)
    }

    /// Chars of the line at list row `i` (0 for none).
    fn len_at(&self, i: usize) -> usize {
        self.line_at(i).map_or(0, |l| l.len())
    }

    /// Byte offset of char `ch` in the line at list row `i`.
    fn byte_at(&self, i: usize, ch: usize) -> usize {
        self.line_at(i).map_or(0, |l| l.byte_of(ch))
    }

    /// Display column of char `ch` in the line at list row `i`.
    fn display_col_at(&self, i: usize, ch: usize) -> usize {
        self.line_at(i).map_or(0, |l| l.display_col(ch))
    }

    /// The char nearest display column `col` in the line at list row `i`.
    fn char_at_col_at(&self, i: usize, col: usize) -> usize {
        self.line_at(i).map_or(0, |l| l.char_at_col(col))
    }
}

/// One side (0 left, 1 right) of a diff as shown in `view`. Caret rows are
/// diff rows (`FileDiff::rows`); a fold bar shows its `first` row.
pub struct SideView<'a> {
    pub diff: &'a FileDiff,
    pub view: &'a [ViewRow],
    pub side: usize,
}

impl<'a> SideView<'a> {
    /// Raw line of diff row `row` on this side; `None` for padding or past the end.
    fn diff_line(&self, row: usize) -> Option<Line<'a>> {
        let r = self.diff.rows.get(row)?;
        let idx = if self.side == 0 { r.left } else { r.right }?;
        self.diff.raw_line_at(self.side, idx)
    }
}

impl Lines for SideView<'_> {
    fn line_at(&self, i: usize) -> Option<Line<'_>> {
        let ViewRow::Row(k) = *self.view.get(i)? else {
            return None;
        };
        self.diff_line(k)
    }

    fn rows(&self) -> usize {
        self.view.len()
    }

    /// List row showing diff row `row` (its fold bar when hidden).
    fn list_row(&self, row: usize) -> usize {
        match locate(self.view, row) {
            Some(Ok(i)) | Some(Err(i)) => i,
            None => self.view.len().saturating_sub(1),
        }
    }

    /// Diff row of list row `i` (a fold bar: its first row).
    fn diff_row(&self, i: usize) -> usize {
        match self.view.get(i) {
            Some(ViewRow::Row(k)) => *k,
            Some(ViewRow::Fold { first, .. }) => *first,
            None => 0,
        }
    }

    fn pos_rows(&self) -> usize {
        self.diff.rows.len()
    }

    fn row_line(&self, row: usize) -> Option<Line<'_>> {
        self.diff_line(row)
    }

    /// A trailing fold hides lines the copy must include: end on its last row.
    fn doc_end(&self) -> Pos {
        let last = self.view.len().saturating_sub(1);
        match self.view.get(last) {
            Some(&ViewRow::Fold { first, count }) => {
                let row = first + count - 1;
                Pos {
                    row,
                    ch: self.diff_line(row).map_or(0, |l| l.len()),
                }
            }
            _ => Pos {
                row: self.diff_row(last),
                ch: self.len_at(last),
            },
        }
    }

    /// (line index of this side, char): padding stands for the start of the
    /// next real line, or the end of the file.
    fn text_pos(&self, p: Pos) -> (usize, usize) {
        let rows = &self.diff.rows;
        let line_of = |k: usize| {
            if self.side == 0 {
                rows[k].left
            } else {
                rows[k].right
            }
        };
        if p.row < rows.len() {
            if let Some(idx) = line_of(p.row) {
                return (idx, p.ch);
            }
            if let Some(idx) = (p.row..rows.len()).find_map(line_of) {
                return (idx, 0);
            }
        }
        let lines = if self.side == 0 {
            &self.diff.raw_left
        } else {
            &self.diff.raw_right
        };
        (lines.len(), 0)
    }

    fn text_line(&self, i: usize) -> Option<Line<'_>> {
        self.diff.raw_line_at(self.side, i)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Punct,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Punct
    }
}

pub fn move_caret(v: &impl Lines, c: &mut Caret, m: Move, extend: bool) {
    if v.rows() == 0 {
        return;
    }
    if !extend && let Some((start, end)) = c.selection() {
        match m {
            Move::Left => return *c = Caret::at(start),
            Move::Right => return *c = Caret::at(end),
            _ => {}
        }
    }
    let i = v.list_row(c.pos.row);
    // A stale position (after a reload, say) may lie beyond the line.
    let ch = c.pos.ch.min(v.len_at(i));
    let last = v.rows() - 1;
    let mut goal = None;
    let pos = match m {
        Move::Left | Move::WordLeft => {
            if ch == 0 {
                match (0..i).rev().find(|&j| v.line(j).is_some()) {
                    Some(j) => Pos {
                        row: v.diff_row(j),
                        ch: v.len_at(j),
                    },
                    None => Pos {
                        row: v.diff_row(i),
                        ch: 0,
                    },
                }
            } else {
                let to = if m == Move::WordLeft {
                    // Back from the caret: white space, then one class run.
                    let line = v.line(i).unwrap_or("");
                    let mut before = line[..v.byte_at(i, ch)].chars().rev().peekable();
                    let mut back = 0;
                    while before.next_if(|&x| class(x) == Class::Space).is_some() {
                        back += 1;
                    }
                    if let Some(k) = before.peek().map(|&x| class(x)) {
                        back += before.take_while(|&x| class(x) == k).count();
                    }
                    ch - back
                } else {
                    ch - 1
                };
                Pos {
                    row: v.diff_row(i),
                    ch: to,
                }
            }
        }
        Move::Right | Move::WordRight => {
            let len = v.len_at(i);
            if ch >= len {
                match (i + 1..=last).find(|&j| v.line(j).is_some()) {
                    Some(j) => Pos {
                        row: v.diff_row(j),
                        ch: 0,
                    },
                    None => Pos {
                        row: v.diff_row(i),
                        ch: len,
                    },
                }
            } else {
                let to = if m == Move::WordRight {
                    // On from the caret: its class run, then white space.
                    let line = v.line(i).unwrap_or("");
                    let mut after = line[v.byte_at(i, ch)..].chars().peekable();
                    let mut on = 0;
                    if let Some(k) = after.peek().map(|&x| class(x))
                        && k != Class::Space
                    {
                        while after.next_if(|&x| class(x) == k).is_some() {
                            on += 1;
                        }
                    }
                    on + ch + after.take_while(|&x| class(x) == Class::Space).count()
                } else {
                    ch + 1
                };
                Pos {
                    row: v.diff_row(i),
                    ch: to,
                }
            }
        }
        Move::Home => {
            let line = v.line(i).unwrap_or("");
            let first = line
                .chars()
                .take_while(|&x| class(x) == Class::Space)
                .count();
            Pos {
                row: v.diff_row(i),
                ch: if ch == first { 0 } else { first },
            }
        }
        Move::End => Pos {
            row: v.diff_row(i),
            ch: v.len_at(i),
        },
        Move::DocStart => Pos {
            row: v.diff_row(0),
            ch: 0,
        },
        Move::DocEnd => Pos {
            row: v.diff_row(last),
            ch: v.len_at(last),
        },
        Move::Up | Move::Down | Move::PageUp(_) | Move::PageDown(_) => {
            let col = c.goal.unwrap_or_else(|| v.display_col_at(i, ch));
            let j = match m {
                Move::Up => i.saturating_sub(1),
                Move::Down => (i + 1).min(last),
                Move::PageUp(n) => i.saturating_sub(n),
                Move::PageDown(n) => (i + n).min(last),
                _ => unreachable!(),
            };
            if j == i {
                // At the edge the caret and its goal stay exactly where they
                // are; a plain move still drops the selection.
                if !extend {
                    c.anchor = c.pos;
                }
                return;
            }
            goal = Some(col);
            Pos {
                row: v.diff_row(j),
                ch: v.char_at_col_at(j, col),
            }
        }
    };
    c.pos = pos;
    c.goal = goal;
    if !extend {
        c.anchor = pos;
    }
}

/// Where the caret and selection are drawn: list rows and display columns.
/// `row` is -1 when the view is empty; `sel_start == sel_end` when nothing is selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drawn {
    pub row: i32,
    pub col: i32,
    pub sel_start: (i32, i32),
    pub sel_end: (i32, i32),
}

fn xy(v: &impl Lines, p: Pos) -> (i32, i32) {
    let i = v.list_row(p.row);
    (i as i32, v.display_col_at(i, p.ch) as i32)
}

pub fn drawn(v: &impl Lines, c: &Caret) -> Drawn {
    if v.rows() == 0 {
        return Drawn {
            row: -1,
            col: 0,
            sel_start: (-1, 0),
            sel_end: (-1, 0),
        };
    }
    let (row, col) = xy(v, c.pos);
    let (sel_start, sel_end) = match c.selection() {
        Some((a, b)) => (xy(v, a), xy(v, b)),
        None => ((row, col), (row, col)),
    };
    Drawn {
        row,
        col,
        sel_start,
        sel_end,
    }
}

/// The caret at list row `i` (clamped) and display column `col` (clamped to
/// the nearest char boundary).
pub fn pos_at(v: &impl Lines, i: i32, col: i32) -> Pos {
    if v.rows() == 0 {
        return Pos::default();
    }
    let i = i.clamp(0, v.rows() as i32 - 1) as usize;
    Pos {
        row: v.diff_row(i),
        ch: v.char_at_col_at(i, col.max(0) as usize),
    }
}

/// Selects the run of the class of the char at `at`, or of the char before it
/// at the end of a line. On a padding row or empty line nothing is selected.
pub fn select_word(v: &impl Lines, c: &mut Caret, at: Pos) {
    c.goal = None;
    let line = v
        .line_at(v.list_row(at.row))
        .unwrap_or(Line::plain("", DEFAULT_TAB_SIZE));
    let len = line.len();
    if len == 0 {
        *c = Caret::at(Pos { row: at.row, ch: 0 });
        return;
    }
    // Scan both ways from the clicked char, never from the line's start.
    let idx = at.ch.min(len - 1);
    let b = line.byte_of(idx);
    let mut after = line.text[b..].chars();
    let k = after.next().map_or(Class::Space, class);
    let start = idx
        - line.text[..b]
            .chars()
            .rev()
            .take_while(|&x| class(x) == k)
            .count();
    let end = idx + 1 + after.take_while(|&x| class(x) == k).count();
    c.anchor = Pos {
        row: at.row,
        ch: start,
    };
    c.pos = Pos {
        row: at.row,
        ch: end,
    };
}

pub fn select_all(v: &impl Lines, c: &mut Caret) {
    if v.rows() == 0 {
        return;
    }
    c.anchor = Pos {
        row: v.diff_row(0),
        ch: 0,
    };
    c.pos = v.doc_end();
    c.goal = None;
}

/// Brings rows and chars back inside the (possibly new) diff.
pub fn clamp(v: &impl Lines, c: &mut Caret) {
    let Some(last) = v.pos_rows().checked_sub(1) else {
        *c = Caret::default();
        return;
    };
    let fix = |p: Pos| {
        let row = p.row.min(last);
        let len = v.row_line(row).map_or(0, |l| l.len());
        Pos {
            row,
            ch: p.ch.min(len),
        }
    };
    c.pos = fix(c.pos);
    c.anchor = fix(c.anchor);
}

/// The selected raw text, lines joined with `\n`; `None` when empty.
pub fn selection_text(v: &impl Lines, c: &Caret) -> Option<String> {
    let (a, b) = c.selection()?;
    let (la, ca) = v.text_pos(a);
    let (lb, cb) = v.text_pos(b);
    if (la, ca) == (lb, cb) {
        return None;
    }
    let line = |i: usize| v.text_line(i).unwrap_or(Line::plain("", DEFAULT_TAB_SIZE));
    // Sliced by byte offset: no walk over the chars before the selection.
    let from = |i: usize, n: usize| {
        let l = line(i);
        &l.text[l.byte_of(n)..]
    };
    let upto = |i: usize, n: usize| {
        let l = line(i);
        &l.text[..l.byte_of(n)]
    };
    if la == lb {
        let l = line(la);
        let a = l.byte_of(ca);
        return Some(l.text[a..l.byte_of(cb).max(a)].to_owned());
    }
    let mut out = from(la, ca).to_owned();
    for i in la + 1..lb {
        out.push('\n');
        out.push_str(line(i).text);
    }
    out.push('\n');
    out.push_str(upto(lb, cb));
    Some(out)
}

/// Characters of margin kept between the caret and the viewport's side edges.
pub const H_MARGIN_CHARS: f32 = 4.0;

/// Rows moved by PgUp / PgDn: a page minus one row, at least one.
pub fn page_rows(view_h: f32, row_h: f32) -> usize {
    if row_h <= 0.0 {
        return 1;
    }
    ((view_h / row_h).floor() as usize).saturating_sub(1).max(1)
}

/// New scroll-y (<= 0) with list row `i` fully inside the viewport, scrolling
/// as little as possible.
pub fn scroll_to_row(i: usize, row_h: f32, view_h: f32, rows: usize, y: f32) -> f32 {
    let top = i as f32 * row_h;
    let bottom = top + row_h;
    let mut y = y;
    if top < -y {
        y = -top;
    } else if bottom > -y + view_h {
        y = view_h - bottom;
    }
    let min = -(rows as f32 * row_h - view_h).max(0.0);
    y.clamp(min, 0.0)
}

/// New horizontal offset (>= 0, how far the content is scrolled left) keeping
/// column `col` at least `H_MARGIN_CHARS` from the viewport edges. The content
/// is `(max_cols + 1)` chars wide so the end of the longest line is reachable.
pub fn h_offset_to_col(col: usize, char_w: f32, text_w: f32, max_cols: usize, offset: f32) -> f32 {
    let x = col as f32 * char_w;
    let margin = H_MARGIN_CHARS * char_w;
    let mut off = offset;
    if x - margin < off {
        off = x - margin;
    } else if x + margin > off + text_w {
        off = x + margin - text_w;
    }
    let max = ((max_cols + 1) as f32 * char_w - text_w).max(0.0);
    off.clamp(0.0, max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use koopagit_core::diff::{char_at_col, display_col};
    use koopagit_core::diffload::{Content, file_diff, fold};
    use std::collections::BTreeSet;

    // rows: 0 Equal "  foo_bar(x, y);" | 1 Removed "gone" | 2 Equal "\tz" | 3 Added "added"
    fn small() -> FileDiff {
        file_diff(
            &Content::Text("  foo_bar(x, y);\ngone\n\tz\n".into()),
            &Content::Text("  foo_bar(x, y);\n\tz\nadded\n".into()),
            &Default::default(),
        )
    }

    // 41 lines, line 10 changed: view = Fold(0,7), rows 7..=13, Fold(14,27)
    fn folded() -> FileDiff {
        let old: String = (0..41).map(|i| format!("line {i}\n")).collect();
        let new = old.replace("line 10\n", "line ten\n");
        file_diff(
            &Content::Text(old),
            &Content::Text(new),
            &Default::default(),
        )
    }

    fn at(row: usize, ch: usize) -> Pos {
        Pos { row, ch }
    }

    fn view_of(d: &FileDiff) -> Vec<ViewRow> {
        fold(&d.rows, false, &BTreeSet::new())
    }

    fn go(v: &SideView, from: Pos, m: Move) -> Pos {
        let mut c = Caret::at(from);
        move_caret(v, &mut c, m, false);
        assert_eq!(c.anchor, c.pos);
        c.pos
    }

    #[test]
    fn left_right_cross_rows_and_skip_padding_and_folds() {
        let d = small();
        let view = view_of(&d);
        let r = SideView {
            diff: &d,
            view: &view,
            side: 1,
        };
        assert_eq!(go(&r, at(0, 16), Move::Right), at(2, 0));
        assert_eq!(go(&r, at(2, 0), Move::Left), at(0, 16));
        assert_eq!(go(&r, at(0, 0), Move::Left), at(0, 0));
        assert_eq!(go(&r, at(1, 0), Move::Right), at(2, 0));
        assert_eq!(go(&r, at(1, 0), Move::Left), at(0, 16));
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        assert_eq!(go(&l, at(0, 16), Move::Right), at(1, 0));
        let fd = folded();
        let fview = view_of(&fd);
        let fl = SideView {
            diff: &fd,
            view: &fview,
            side: 0,
        };
        assert_eq!(go(&fl, at(7, 0), Move::Left), at(7, 0));
        assert_eq!(go(&fl, at(13, 7), Move::Right), at(13, 7));
    }

    #[test]
    fn word_moves_follow_char_classes() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        for (from, to) in [(0, 2), (2, 9), (9, 10), (10, 11), (11, 13), (14, 16)] {
            assert_eq!(
                go(&l, at(0, from), Move::WordRight),
                at(0, to),
                "from {from}"
            );
        }
        assert_eq!(go(&l, at(0, 16), Move::WordRight), at(1, 0));
        for (from, to) in [(16, 14), (14, 13), (13, 11), (2, 0)] {
            assert_eq!(
                go(&l, at(0, from), Move::WordLeft),
                at(0, to),
                "from {from}"
            );
        }
    }

    #[test]
    fn smart_home_and_end() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let mut c = Caret::at(at(0, 9));
        for want in [2, 0, 2] {
            move_caret(&l, &mut c, Move::Home, false);
            assert_eq!(c.pos, at(0, want));
        }
        assert_eq!(go(&l, at(0, 9), Move::End), at(0, 16));
        assert_eq!(go(&l, at(2, 0), Move::Home), at(2, 1));
        assert_eq!(go(&l, at(2, 0), Move::End), at(2, 2));
    }

    #[test]
    fn up_down_keep_the_goal_display_column() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let mut c = Caret::at(at(0, 5));
        for (m, want) in [
            (Move::Down, at(1, 4)),
            (Move::Down, at(2, 2)),
            (Move::Up, at(1, 4)),
            (Move::Up, at(0, 5)),
        ] {
            move_caret(&l, &mut c, m, false);
            assert_eq!(c.pos, want);
        }
        let r = SideView {
            diff: &d,
            view: &view,
            side: 1,
        };
        let mut c = Caret::at(at(0, 5));
        move_caret(&r, &mut c, Move::Down, false);
        assert_eq!(c.pos, at(1, 0));
        move_caret(&r, &mut c, Move::Down, false);
        assert_eq!(c.pos, at(2, 2));
        let mut c = Caret::at(at(3, 0));
        move_caret(&l, &mut c, Move::Down, false);
        assert_eq!(c.pos, at(3, 0));
        let mut c = Caret::at(at(0, 5));
        move_caret(&l, &mut c, Move::Down, false);
        assert!(c.goal.is_some());
        move_caret(&l, &mut c, Move::Right, false);
        assert_eq!(c.goal, None);
    }

    #[test]
    fn pages_and_document_ends() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let r = SideView {
            diff: &d,
            view: &view,
            side: 1,
        };
        assert_eq!(go(&l, at(0, 0), Move::PageDown(2)), at(2, 0));
        assert_eq!(go(&l, at(2, 0), Move::PageUp(10)), at(0, 0));
        assert_eq!(go(&l, at(0, 3), Move::DocEnd), at(3, 0));
        assert_eq!(go(&r, at(0, 3), Move::DocEnd), at(3, 5));
        assert_eq!(go(&r, at(2, 1), Move::DocStart), at(0, 0));
    }

    #[test]
    fn fold_bars_hold_the_caret() {
        let d = folded();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let mut c = Caret::at(at(7, 3));
        move_caret(&l, &mut c, Move::Up, false);
        assert_eq!(c.pos, at(0, 0));
        move_caret(&l, &mut c, Move::Down, false);
        assert_eq!(c.pos, at(7, 3));
    }

    #[test]
    fn shift_extends_and_plain_moves_collapse() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let mut c = Caret::at(at(0, 2));
        move_caret(&l, &mut c, Move::End, true);
        assert_eq!((c.pos, c.anchor), (at(0, 16), at(0, 2)));
        move_caret(&l, &mut c, Move::Down, true);
        assert_eq!((c.pos, c.anchor), (at(1, 4), at(0, 2)));
        assert_eq!(c.selection(), Some((at(0, 2), at(1, 4))));
        let back = Caret {
            pos: at(0, 2),
            anchor: at(1, 4),
            goal: None,
        };
        assert_eq!(back.selection(), Some((at(0, 2), at(1, 4))));
        move_caret(&l, &mut c, Move::Left, false);
        assert_eq!((c.pos, c.anchor), (at(0, 2), at(0, 2)));
        for _ in 0..3 {
            move_caret(&l, &mut c, Move::Right, true);
        }
        move_caret(&l, &mut c, Move::Right, false);
        assert_eq!((c.pos, c.anchor), (at(0, 5), at(0, 5)));
    }

    #[test]
    fn drawn_uses_list_rows_and_display_columns() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let want = Drawn {
            row: 2,
            col: 4,
            sel_start: (0, 2),
            sel_end: (2, 4),
        };
        let c = Caret {
            pos: at(2, 1),
            anchor: at(0, 2),
            goal: None,
        };
        assert_eq!(drawn(&l, &c), want);
        let swapped = Caret {
            pos: at(0, 2),
            anchor: at(2, 1),
            goal: None,
        };
        assert_eq!(drawn(&l, &swapped).sel_start, want.sel_start);
        assert_eq!(drawn(&l, &swapped).sel_end, want.sel_end);
        let fd = folded();
        let fview = view_of(&fd);
        let fl = SideView {
            diff: &fd,
            view: &fview,
            side: 0,
        };
        let dr = drawn(&fl, &Caret::at(at(3, 0)));
        assert_eq!((dr.row, dr.col), (0, 0));
        let empty = SideView {
            diff: &d,
            view: &[],
            side: 0,
        };
        assert_eq!(drawn(&empty, &Caret::default()).row, -1);
    }

    #[test]
    fn copy_is_the_side_text_between_the_ends() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let r = SideView {
            diff: &d,
            view: &view,
            side: 1,
        };
        let sel = |a: Pos, p: Pos| Caret {
            pos: p,
            anchor: a,
            goal: None,
        };
        assert_eq!(
            selection_text(&l, &sel(at(0, 2), at(2, 2))).as_deref(),
            Some("foo_bar(x, y);\ngone\n\tz")
        );
        assert_eq!(
            selection_text(&r, &sel(at(0, 2), at(3, 5))).as_deref(),
            Some("foo_bar(x, y);\n\tz\nadded")
        );
        assert_eq!(
            selection_text(&r, &sel(at(0, 16), at(1, 0))).as_deref(),
            Some("\n")
        );
        assert_eq!(
            selection_text(&l, &sel(at(2, 2), at(0, 2))),
            selection_text(&l, &sel(at(0, 2), at(2, 2)))
        );
        assert_eq!(selection_text(&l, &Caret::at(at(1, 2))), None);
        let fd = folded();
        let fview = view_of(&fd);
        let fl = SideView {
            diff: &fd,
            view: &fview,
            side: 0,
        };
        let want: String = (5..16).map(|i| format!("line {i}\n")).collect();
        assert_eq!(selection_text(&fl, &sel(at(5, 0), at(16, 0))), Some(want));
        let cd = file_diff(
            &Content::Text("a\r\nb\r\n".into()),
            &Content::Text("a\r\nb\r\n".into()),
            &Default::default(),
        );
        let cview = view_of(&cd);
        let cl = SideView {
            diff: &cd,
            view: &cview,
            side: 0,
        };
        assert_eq!(
            selection_text(&cl, &sel(at(0, 0), at(1, 1))).as_deref(),
            Some("a\nb")
        );
    }

    #[test]
    fn select_all_and_words() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let r = SideView {
            diff: &d,
            view: &view,
            side: 1,
        };
        let mut c = Caret::default();
        select_all(&l, &mut c);
        assert_eq!(
            selection_text(&l, &c).as_deref(),
            Some("  foo_bar(x, y);\ngone\n\tz\n")
        );
        select_all(&r, &mut c);
        assert_eq!(
            selection_text(&r, &c).as_deref(),
            Some("  foo_bar(x, y);\n\tz\nadded")
        );
        for (click, a, p) in [(4, 2, 9), (12, 12, 13), (16, 14, 16)] {
            select_word(&l, &mut c, at(0, click));
            assert_eq!((c.anchor, c.pos), (at(0, a), at(0, p)), "click {click}");
        }
    }

    #[test]
    fn pointer_columns_land_on_char_boundaries() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let r = SideView {
            diff: &d,
            view: &view,
            side: 1,
        };
        assert_eq!(pos_at(&l, 2, 3), at(2, 1));
        assert_eq!(pos_at(&l, 2, 1), at(2, 0));
        assert_eq!(pos_at(&l, 0, 999), at(0, 16));
        assert_eq!(pos_at(&r, 1, 7), at(1, 0));
        assert_eq!(pos_at(&r, 99, 0), at(3, 0));
        assert_eq!(pos_at(&r, -5, 0), at(0, 0));
    }

    #[test]
    fn clamp_after_a_shorter_diff() {
        let d = file_diff(
            &Content::Text("ab\n".into()),
            &Content::Text("ab\n".into()),
            &Default::default(),
        );
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let mut c = Caret {
            pos: at(3, 5),
            anchor: at(2, 1),
            goal: None,
        };
        clamp(&l, &mut c);
        assert_eq!((c.pos, c.anchor), (at(0, 2), at(0, 1)));
    }

    #[test]
    fn scroll_maths() {
        assert_eq!(page_rows(100.0, 20.0), 4);
        assert_eq!(page_rows(10.0, 20.0), 1);
        for (i, y, want) in [
            (2, 0.0, 0.0),
            (7, 0.0, -60.0),
            (3, -200.0, -60.0),
            (49, 0.0, -900.0),
        ] {
            assert_eq!(scroll_to_row(i, 20.0, 100.0, 50, y), want, "row {i}");
        }
        for (col, off, want) in [
            (5, 0.0, 0.0),
            (30, 0.0, 140.0),
            (2, 140.0, 0.0),
            (100, 0.0, 810.0),
        ] {
            assert_eq!(
                h_offset_to_col(col, 10.0, 200.0, 100, off),
                want,
                "col {col}"
            );
        }
    }

    #[test]
    fn stale_chars_are_clamped_and_edges_leave_the_caret_alone() {
        let d = small();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        assert_eq!(go(&l, at(0, 99), Move::WordLeft), at(0, 14));
        assert_eq!(go(&l, at(0, 99), Move::Left), at(0, 15));
        assert_eq!(go(&l, at(0, 99), Move::WordRight), at(1, 0));
        let r = SideView {
            diff: &d,
            view: &view,
            side: 1,
        };
        for (from, m) in [(at(3, 1), Move::Down), (at(0, 1), Move::Up)] {
            let mut c = Caret {
                pos: from,
                anchor: from,
                goal: Some(4),
            };
            let before = c;
            move_caret(&r, &mut c, m, false);
            assert_eq!(c, before);
            move_caret(&r, &mut c, m, true);
            assert_eq!(c, before);
        }
    }

    #[test]
    fn plain_moves_at_the_edges_drop_the_selection() {
        let d = small();
        let view = view_of(&d);
        let r = SideView {
            diff: &d,
            view: &view,
            side: 1,
        };
        for (from, anchor, m) in [
            (at(3, 1), at(0, 2), Move::Down),
            (at(3, 1), at(0, 2), Move::PageDown(5)),
            (at(0, 1), at(3, 2), Move::Up),
            (at(0, 1), at(3, 2), Move::PageUp(5)),
        ] {
            let selected = Caret {
                pos: from,
                anchor,
                goal: Some(4),
            };
            // Shift keeps the selection where the caret cannot go further.
            let mut c = selected;
            move_caret(&r, &mut c, m, true);
            assert_eq!(c, selected, "{m:?} extending");
            // A plain move drops it; the caret and its goal stay.
            let mut c = selected;
            move_caret(&r, &mut c, m, false);
            assert_eq!(
                c,
                Caret {
                    pos: from,
                    anchor: from,
                    goal: Some(4)
                },
                "{m:?}"
            );
        }
    }

    /// Rows 0 "x\ty", 1 a 100,000-char line, 2 "short": both sides equal.
    /// The long line is "  ", 11,110 times "ab\tæ€ cd," (9 chars, 12
    /// display columns from a column that is 2 past a tab stop), then 8 'z'.
    /// Unit `k` starts at char `2 + 9k` and display column `2 + 12k`.
    fn long_line() -> (FileDiff, String) {
        let long = format!("  {}{}", "ab\tæ€ cd,".repeat(11_110), "z".repeat(8));
        assert_eq!(long.chars().count(), 100_000);
        let text = format!("x\ty\n{long}\nshort\n");
        let d = file_diff(
            &Content::Text(text.clone()),
            &Content::Text(text),
            &Default::default(),
        );
        assert!(d.long_lines.left.iter().any(|l| l.line == 1));
        (d, long)
    }

    #[test]
    fn caret_on_a_long_line() {
        let (d, long) = long_line();
        let view = view_of(&d);
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        // Unit 5000: 'a' at 45,002 (column 60,002), tab at 45,004
        // (columns 60,004 to 60,008), 'æ' at 45,005 (column 60,008).
        assert_eq!(display_col(&long, 45_002, 4), 60_002);
        assert_eq!(display_col(&long, 45_005, 4), 60_008);
        for (from, m, to) in [
            (45_002, Move::Right, 45_003),
            (45_002, Move::Left, 45_001),
            (45_002, Move::WordRight, 45_005),
            (45_005, Move::WordRight, 45_006),
            (45_002, Move::WordLeft, 45_001),
            (45_005, Move::WordLeft, 45_002),
            (45_002, Move::Home, 2),
            (2, Move::Home, 0),
            (45_002, Move::End, 100_000),
        ] {
            assert_eq!(go(&l, at(1, from), m), at(1, to), "{m:?} from {from}");
        }
        assert_eq!(go(&l, at(1, 100_000), Move::Right), at(2, 0));
        assert_eq!(go(&l, at(2, 0), Move::Left), at(1, 100_000));
        assert_eq!(go(&l, at(1, 99_992), Move::WordLeft), at(1, 99_991));
        assert_eq!(go(&l, at(1, 0), Move::WordRight), at(1, 2));
        // Up and Down between the long line and the short ones.
        let mut c = Caret::at(at(0, 2));
        move_caret(&l, &mut c, Move::Down, false);
        assert_eq!(c.pos, at(1, char_at_col(&long, 4, 4)));
        assert_eq!(c.pos, at(1, 4));
        let mut c = Caret::at(at(1, 45_005));
        move_caret(&l, &mut c, Move::Down, false);
        assert_eq!((c.pos, c.goal), (at(2, 5), Some(60_008)));
        move_caret(&l, &mut c, Move::Up, false);
        assert_eq!(c.pos, at(1, 45_005));
        move_caret(&l, &mut c, Move::Up, false);
        assert_eq!(c.pos, at(0, 3));
        // The pointer and the drawn caret.
        assert_eq!(pos_at(&l, 1, 60_008), at(1, 45_005));
        assert_eq!(pos_at(&l, 1, 60_005), at(1, char_at_col(&long, 60_005, 4)));
        assert_eq!(pos_at(&l, 1, 60_005), at(1, 45_004));
        assert_eq!(pos_at(&l, 1, 60_007), at(1, 45_005));
        assert_eq!(pos_at(&l, 1, 999_999), at(1, 100_000));
        let dr = drawn(
            &l,
            &Caret {
                pos: at(1, 45_005),
                anchor: at(1, 100_000),
                goal: None,
            },
        );
        let end = display_col(&long, 100_000, 4) as i32;
        assert_eq!(end, 2 + 12 * 11_110 + 8);
        assert_eq!((dr.row, dr.col), (1, 60_008));
        assert_eq!((dr.sel_start, dr.sel_end), ((1, 60_008), (1, end)));
        // Word selection and copy.
        let mut c = Caret::default();
        for (click, a, p) in [
            (45_005, 45_005, 45_006),
            (45_002, 45_002, 45_004),
            (45_004, 45_004, 45_005),
            (100_000, 99_992, 100_000),
            (0, 0, 2),
        ] {
            select_word(&l, &mut c, at(1, click));
            assert_eq!((c.anchor, c.pos), (at(1, a), at(1, p)), "click {click}");
        }
        let sel = |a: Pos, p: Pos| Caret {
            pos: p,
            anchor: a,
            goal: None,
        };
        assert_eq!(
            selection_text(&l, &sel(at(1, 45_002), at(1, 45_011))).as_deref(),
            Some("ab\tæ€ cd,")
        );
        assert_eq!(
            selection_text(&l, &sel(at(0, 2), at(1, 4))).as_deref(),
            Some("y\n  ab")
        );
        assert_eq!(
            selection_text(&l, &sel(at(1, 99_996), at(2, 2))).as_deref(),
            Some("zzzz\nsh")
        );
        // Select All ends at the end of the last line; Ctrl+End too.
        select_all(&l, &mut c);
        assert_eq!(c.pos, at(2, 5));
        assert_eq!(go(&l, at(1, 7), Move::DocEnd), at(2, 5));
        // A stale char past the long line's end is clamped.
        let mut c = Caret::at(at(1, 200_000));
        clamp(&l, &mut c);
        assert_eq!(c.pos, at(1, 100_000));
    }

    #[test]
    fn select_all_reaches_past_a_trailing_fold() {
        let d = folded();
        let view = view_of(&d);
        assert!(matches!(view.last(), Some(ViewRow::Fold { .. })));
        let l = SideView {
            diff: &d,
            view: &view,
            side: 0,
        };
        let mut c = Caret::default();
        select_all(&l, &mut c);
        let all: Vec<String> = (0..41).map(|i| format!("line {i}")).collect();
        assert_eq!(selection_text(&l, &c), Some(all.join("\n")));
        assert_eq!(drawn(&l, &c).row, view.len() as i32 - 1);
        let mut m = c;
        move_caret(&l, &mut m, Move::Up, false);
        assert_eq!(m.pos.row, 13);
        assert_eq!(page_rows(100.0, 0.0), 1);
    }
}

#[cfg(test)]
mod plain_lines_tests {
    use super::*;

    /// A second `Lines`: a plain list of lines, one caret row per line.
    struct Plain(Vec<&'static str>);

    impl Lines for Plain {
        fn line_at(&self, i: usize) -> Option<Line<'_>> {
            self.0.get(i).map(|t| Line::plain(t, 4))
        }
        fn rows(&self) -> usize {
            self.0.len()
        }
    }

    fn at(row: usize, ch: usize) -> Pos {
        Pos { row, ch }
    }

    fn go(v: &impl Lines, from: Pos, m: Move) -> Pos {
        let mut c = Caret::at(from);
        move_caret(v, &mut c, m, false);
        c.pos
    }

    #[test]
    fn moves_run_on_a_plain_list() {
        let v = Plain(vec!["@@ -1 +1 @@", "-old line", "+new\tline", ""]);
        assert_eq!(go(&v, at(0, 0), Move::Left), at(0, 0));
        assert_eq!(go(&v, at(0, 11), Move::Right), at(1, 0));
        assert_eq!(go(&v, at(1, 0), Move::Left), at(0, 11));
        assert_eq!(go(&v, at(1, 1), Move::WordRight), at(1, 5));
        assert_eq!(go(&v, at(1, 4), Move::End), at(1, 9));
        assert_eq!(go(&v, at(1, 9), Move::Down), at(2, 6));
        assert_eq!(go(&v, at(2, 6), Move::Down), at(3, 0));
        assert_eq!(go(&v, at(1, 3), Move::DocEnd), at(3, 0));
        assert_eq!(go(&v, at(2, 3), Move::DocStart), at(0, 0));
        assert_eq!(go(&v, at(0, 3), Move::PageDown(2)), at(2, 3));
        // Display columns follow the tab: col 9 of "+new\tline" is char 6.
        assert_eq!(pos_at(&v, 2, 9), at(2, 6));
        let mut c = Caret::at(at(2, 6));
        assert_eq!(drawn(&v, &c).col, 9);
        select_word(&v, &mut c, at(1, 2));
        assert_eq!((c.anchor, c.pos), (at(1, 1), at(1, 4)));
        assert_eq!(selection_text(&v, &c).as_deref(), Some("old"));
    }

    #[test]
    fn select_all_and_copy_on_a_plain_list() {
        let v = Plain(vec!["a", "\tb", "c"]);
        let mut c = Caret::default();
        select_all(&v, &mut c);
        assert_eq!((c.anchor, c.pos), (at(0, 0), at(2, 1)));
        assert_eq!(selection_text(&v, &c).as_deref(), Some("a\n\tb\nc"));
        c.anchor = at(1, 1);
        assert_eq!(selection_text(&v, &c).as_deref(), Some("b\nc"));
        // A shorter list clamps the caret.
        let short = Plain(vec!["xy"]);
        clamp(&short, &mut c);
        assert_eq!((c.anchor, c.pos), (at(0, 1), at(0, 1)));
        let empty = Plain(vec![]);
        clamp(&empty, &mut c);
        assert_eq!(c, Caret::default());
        assert_eq!(drawn(&empty, &c).row, -1);
        select_all(&empty, &mut c);
        assert_eq!(selection_text(&empty, &c), None);
    }
}
