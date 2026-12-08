//! Caret model of the diff pane: positions, selection and keyboard moves on
//! one side of a diff, independent of any GUI types.

use koopagit_core::diff::{char_at_col, display_col};
use koopagit_core::diffload::{FileDiff, ViewRow, locate};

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

/// One side (0 left, 1 right) of a diff as shown in `view`.
pub struct SideView<'a> {
    pub diff: &'a FileDiff,
    pub view: &'a [ViewRow],
    pub side: usize,
}

impl<'a> SideView<'a> {
    /// Raw line at list row `i`; `None` for padding, a fold bar or past the end.
    pub fn line(&self, i: usize) -> Option<&'a str> {
        let ViewRow::Row(k) = *self.view.get(i)? else {
            return None;
        };
        let row = self.diff.rows.get(k)?;
        if self.side == 0 {
            self.diff.raw_left.get(row.left?)
        } else {
            self.diff.raw_right.get(row.right?)
        }
        .map(String::as_str)
    }

    /// List row showing diff row `row` (its fold bar when hidden).
    pub fn list_row(&self, row: usize) -> usize {
        match locate(self.view, row) {
            Some(Ok(i)) | Some(Err(i)) => i,
            None => self.view.len().saturating_sub(1),
        }
    }

    /// Diff row of list row `i` (a fold bar: its first row).
    pub fn diff_row(&self, i: usize) -> usize {
        match self.view.get(i) {
            Some(ViewRow::Row(k)) => *k,
            Some(ViewRow::Fold { first, .. }) => *first,
            None => 0,
        }
    }

    fn len_at(&self, i: usize) -> usize {
        self.line(i).map_or(0, |l| l.chars().count())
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

pub fn move_caret(v: &SideView, c: &mut Caret, m: Move, extend: bool) {
    if v.view.is_empty() {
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
    let last = v.view.len() - 1;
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
                let chars: Vec<char> = v.line(i).unwrap_or("").chars().collect();
                let mut to = ch - 1;
                if m == Move::WordLeft {
                    to = ch;
                    while to > 0 && class(chars[to - 1]) == Class::Space {
                        to -= 1;
                    }
                    if to > 0 {
                        let k = class(chars[to - 1]);
                        while to > 0 && class(chars[to - 1]) == k {
                            to -= 1;
                        }
                    }
                }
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
                let chars: Vec<char> = v.line(i).unwrap_or("").chars().collect();
                let mut to = ch + 1;
                if m == Move::WordRight {
                    to = ch;
                    let k = class(chars[to]);
                    if k != Class::Space {
                        while to < len && class(chars[to]) == k {
                            to += 1;
                        }
                    }
                    while to < len && class(chars[to]) == Class::Space {
                        to += 1;
                    }
                }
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
            let col = c
                .goal
                .unwrap_or_else(|| display_col(v.line(i).unwrap_or(""), ch));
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
                ch: v.line(j).map_or(0, |l| char_at_col(l, col)),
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

fn xy(v: &SideView, p: Pos) -> (i32, i32) {
    let i = v.list_row(p.row);
    let col = v.line(i).map_or(0, |l| display_col(l, p.ch));
    (i as i32, col as i32)
}

pub fn drawn(v: &SideView, c: &Caret) -> Drawn {
    if v.view.is_empty() {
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

/// Raw line of diff row `row` on this side; `None` for padding or past the end.
fn row_line<'a>(v: &SideView<'a>, row: usize) -> Option<&'a str> {
    let r = v.diff.rows.get(row)?;
    if v.side == 0 {
        v.diff.raw_left.get(r.left?)
    } else {
        v.diff.raw_right.get(r.right?)
    }
    .map(String::as_str)
}

/// The caret at list row `i` (clamped) and display column `col` (clamped to
/// the nearest char boundary).
pub fn pos_at(v: &SideView, i: i32, col: i32) -> Pos {
    if v.view.is_empty() {
        return Pos::default();
    }
    let i = i.clamp(0, v.view.len() as i32 - 1) as usize;
    Pos {
        row: v.diff_row(i),
        ch: v.line(i).map_or(0, |l| char_at_col(l, col.max(0) as usize)),
    }
}

/// Selects the run of the class of the char at `at`, or of the char before it
/// at the end of a line. On a padding row or empty line nothing is selected.
pub fn select_word(v: &SideView, c: &mut Caret, at: Pos) {
    let chars: Vec<char> = v.line(v.list_row(at.row)).unwrap_or("").chars().collect();
    c.goal = None;
    if chars.is_empty() {
        *c = Caret::at(Pos { row: at.row, ch: 0 });
        return;
    }
    let idx = at.ch.min(chars.len() - 1);
    let k = class(chars[idx]);
    let mut start = idx;
    while start > 0 && class(chars[start - 1]) == k {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && class(chars[end]) == k {
        end += 1;
    }
    c.anchor = Pos {
        row: at.row,
        ch: start,
    };
    c.pos = Pos {
        row: at.row,
        ch: end,
    };
}

pub fn select_all(v: &SideView, c: &mut Caret) {
    if v.view.is_empty() {
        return;
    }
    let last = v.view.len() - 1;
    c.anchor = Pos {
        row: v.diff_row(0),
        ch: 0,
    };
    // A trailing fold hides lines the copy must include: end on its last row.
    c.pos = match v.view[last] {
        ViewRow::Fold { first, count } => {
            let row = first + count - 1;
            Pos {
                row,
                ch: row_line(v, row).map_or(0, |l| l.chars().count()),
            }
        }
        ViewRow::Row(_) => Pos {
            row: v.diff_row(last),
            ch: v.len_at(last),
        },
    };
    c.goal = None;
}

/// Brings rows and chars back inside the (possibly new) diff.
pub fn clamp(v: &SideView, c: &mut Caret) {
    let Some(last) = v.diff.rows.len().checked_sub(1) else {
        *c = Caret::default();
        return;
    };
    let fix = |p: Pos| {
        let row = p.row.min(last);
        let len = row_line(v, row).map_or(0, |l| l.chars().count());
        Pos {
            row,
            ch: p.ch.min(len),
        }
    };
    c.pos = fix(c.pos);
    c.anchor = fix(c.anchor);
}

/// (line index of this side, char) for a caret position. Padding stands for
/// the start of the next real line, or the end of the file.
fn side_pos(v: &SideView, p: Pos) -> (usize, usize) {
    let rows = &v.diff.rows;
    let line_of = |k: usize| {
        if v.side == 0 {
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
    let lines = if v.side == 0 {
        &v.diff.raw_left
    } else {
        &v.diff.raw_right
    };
    (lines.len(), 0)
}

/// The selected raw text of this side, lines joined with `\n`; `None` when empty.
pub fn selection_text(v: &SideView, c: &Caret) -> Option<String> {
    let (a, b) = c.selection()?;
    let (la, ca) = side_pos(v, a);
    let (lb, cb) = side_pos(v, b);
    if (la, ca) == (lb, cb) {
        return None;
    }
    let lines = if v.side == 0 {
        &v.diff.raw_left
    } else {
        &v.diff.raw_right
    };
    let chars_of = |i: usize| lines.get(i).map_or("", String::as_str);
    let from = |s: &str, n: usize| s.chars().skip(n).collect::<String>();
    let upto = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    if la == lb {
        return Some(from(&upto(chars_of(la), cb), ca));
    }
    let mut out = from(chars_of(la), ca);
    for i in la + 1..lb {
        out.push('\n');
        out.push_str(chars_of(i));
    }
    out.push('\n');
    out.push_str(&upto(chars_of(lb), cb));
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
